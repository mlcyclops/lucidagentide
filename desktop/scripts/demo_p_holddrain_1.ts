// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_holddrain_1.ts
//
// P-HOLDDRAIN.1 (ADR-0795): a prompt staged while an agent waits for its worktree setup runs when the setup succeeds,
// with no Fleet card, no Visualize panel and no browser open. Before this increment the staged prompt sat in the
// queue until a card polled and drained it. Against an ISOLATED QA engine (the scripted fake agent over a sample git
// workspace), over HTTP only:
//   1. Settings > Workspace > Agent worktrees gets two setup commands for the sample repository (the user's own list,
//      so no approval is needed): a pause of about 3 s, then a marker file;
//   2. an agent spawned in its own worktree starts that setup;
//   3. two prompts sent to it while the setup runs are staged, not run, and the agent says why;
//   4. nothing drains: this script never calls /api/fleet/drain and no page is open. It only reads /api/fleet/status
//      (a read, which drains nothing) and answers the agent's approval asks, as a person would;
//   5. the setup finishes (marker written), and the engine itself runs the FIRST staged prompt, once;
//   6. the second prompt stays staged (one at a time, as a card drains), and a further wait runs nothing twice.
//
// Boot mode (default): starts `bun desktop/scripts/fleet_demo/start_qa_fleet.mjs <port>` (temp HOME and data root,
// wiped at start), runs, then stops it. Port: LUCID_DEMO_PORT (default 7852). LUCID_DEMO_KEEP=1 leaves it running.
// Attach mode: LUCID_DEMO_URL=http://127.0.0.1:<port>/ of an already running isolated QA engine. Never a user's
// working session: this saves setup commands for the engine's workspace and makes a worktree in it.
//
// Run: bun desktop/scripts/demo_p_holddrain_1.ts

import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO = resolve(import.meta.dir, "..", "..");
const MARKER = ".holddrain-ready";
/** About 3 s, then success, in cmd.exe or /bin/sh. */
const PAUSE_CMD = process.platform === "win32" ? "ping -n 4 127.0.0.1 >nul" : "sleep 3";
const MARKER_CMD = `echo deps-ready> ${MARKER}`;
const FIRST = "Write the release notes and changelog";
const SECOND = "Then do the version bump";

const pause = Bun.sleep;
function assert(cond: unknown, msg: string): asserts cond { if (!cond) throw new Error(msg); }
const log = (...a: unknown[]) => console.log("[holddrain-1]", ...a);

function killTree(child: ChildProcess | null): void {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else { try { process.kill(-child.pid!, "SIGTERM"); } catch { child.kill("SIGTERM"); } }
}

function startEngine(port: number): Promise<ChildProcess> {
  const { promise, resolve: ok, reject: fail } = Promise.withResolvers<ChildProcess>();
  const child = spawn("bun", [join(REPO, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port)], {
    cwd: REPO, stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32",
  });
  let out = "";
  const timer = setTimeout(() => { killTree(child); fail(new Error(`the QA engine was not ready in 180 s:\n${out}`)); }, 180_000);
  child.stdout!.on("data", (b: Buffer) => { out += b.toString(); if (out.includes("QA fleet engine ready")) { clearTimeout(timer); ok(child); } });
  child.stderr!.on("data", (b: Buffer) => { out += b.toString(); });
  child.on("exit", (code) => { clearTimeout(timer); fail(new Error(`the QA engine exited (${code}):\n${out}`)); });
  return promise;
}

async function engineToken(origin: string): Promise<string> {
  const html = await (await fetch(`${origin}/`)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "the engine page carries no token (is this an isolated QA engine?)");
  return token;
}

type Call = (path: string, body?: unknown) => Promise<any>;
function api(origin: string, token: string): Call {
  return async (path, body) => {
    const res = await fetch(`${origin}${path}`, body === undefined
      ? { headers: { "x-lucid-token": token } }
      : { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify(body) });
    const j = await res.json() as { ok?: boolean; data?: unknown; error?: string };
    assert(j?.ok === true, `${path}: ${j?.error ?? res.status}`);
    return j.data;
  };
}

async function waitFor<T>(what: string, fn: () => Promise<T | null | false | undefined>, ms = 90_000): Promise<T> {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    const v = await fn();
    if (v) return v;
    await pause(300);
  }
  throw new Error(`timed out waiting for ${what}`);
}

/** POST a prompt the way a card's Send does and return its stream's events. */
async function sendPrompt(origin: string, token: string, laneId: string, text: string, stageId?: string): Promise<{ type: string }[]> {
  const res = await fetch(`${origin}/api/fleet/prompt`, {
    method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" },
    body: JSON.stringify({ laneId, text, ...(stageId ? { stageId } : {}) }),
  });
  return (await res.text()).split(/\r?\n/).filter(Boolean).map((l) => JSON.parse(l) as { type: string });
}

export async function verifyHoldDrain(origin: string, token: string): Promise<string[]> {
  const call = api(origin, token);
  const results: string[] = [];
  const repo = (await call("/api/worktrees")).repos[0];
  assert(repo, "the engine lists no repository: its workspace must be a git repository");
  const root: string = repo.root;

  // 1. the user's own setup list: a pause, then a marker
  await call("/api/worktrees/setup/save", { root, commands: [PAUSE_CMD, MARKER_CMD], timeoutSec: 60 });
  results.push(`setup commands saved for ${root}: "${PAUSE_CMD}", "${MARKER_CMD}"`);

  // 2. an agent in its own worktree; its setup starts
  const a = await call("/api/fleet/spawn", { cwd: root, worktree: true, name: "holddrain" });
  assert(a.ok && a.lane?.id && a.worktree?.path, `the worktree agent did not start: ${a.reason ?? JSON.stringify(a)}`);
  assert(a.worktree.setup?.state === "running", `the setup is not running: ${JSON.stringify(a.worktree.setup)}`);
  const laneId: string = a.lane.id;
  const startedAt = Date.now();
  results.push(`agent ${laneId} spawned in ${a.worktree.path}; setup running`);

  // 3. two prompts while it runs: both staged
  const first = await sendPrompt(origin, token, laneId, FIRST, `holddrain-${Date.now().toString(36)}-1`);
  assert(first.some((e) => e.type === "staged"), `the first prompt was not staged: ${JSON.stringify(first)}`);
  const second = await sendPrompt(origin, token, laneId, SECOND);
  assert(second.some((e) => e.type === "staged"), `the second prompt was not staged: ${JSON.stringify(second)}`);
  const view = (await call("/api/fleet/status")).lanes.find((l: { id: string }) => l.id === laneId);
  assert(view?.held && view.turns === 0 && view.queued.length === 2, `the agent does not hold both prompts: ${JSON.stringify(view)}`);
  assert(view.setup?.state === "running", `the setup finished before the prompts were staged (${JSON.stringify(view.setup)}): raise the pause`);
  results.push(`both prompts staged while the setup runs ("${view.held}")`);

  // 4 + 5. no card, no drain: the engine runs the first prompt once the setup is done
  let asks = 0;
  const ran = await waitFor("the engine to run the first staged prompt", async () => {
    const l = (await call("/api/fleet/status")).lanes.find((x: { id: string }) => x.id === laneId);
    assert(l, "the agent is gone");
    assert(l.setup?.state !== "failed" && l.setup?.state !== "blocked", `the setup did not succeed: ${JSON.stringify(l.setup)}`);
    if (l.pendingApproval) { asks++; await call("/api/fleet/answer", { laneId, allow: true }); return null; } // a person answering, not a drain
    return l.turns >= 1 && (l.status === "done" || l.status === "awaiting-input") ? l : null;
  });
  const setupMs = Date.now() - startedAt;
  assert(!ran.held, "the agent still says it waits for its setup");
  assert(existsSync(join(a.worktree.path, MARKER)), "the setup reported ok but its marker is missing");
  const users = async (): Promise<string[]> => ((await call(`/api/fleet/transcript?laneId=${encodeURIComponent(laneId)}`)).turns as { role: string; text: string }[]).filter((t) => t.role === "user").map((t) => t.text);
  assert(JSON.stringify(await users()) === JSON.stringify([FIRST]), `the agent's prompts are not just the first staged one: ${JSON.stringify(await users())}`);
  assert(ran.queued.length === 1 && ran.queued[0].text === SECOND, `the second prompt is not still staged: ${JSON.stringify(ran.queued)}`);
  results.push(`setup ok (marker written); the engine ran "${FIRST}" with no page open, ${Math.round(setupMs / 100) / 10} s after spawn${asks ? `, ${asks} approval ask${asks === 1 ? "" : "s"} answered` : ""}`);

  // 6. exactly once: nothing else runs while nobody drains
  await pause(2500);
  const later = (await call("/api/fleet/status")).lanes.find((x: { id: string }) => x.id === laneId);
  assert(later.turns === 1 && later.queued.length === 1, `a second turn ran without a drain: ${JSON.stringify({ turns: later.turns, queued: later.queued })}`);
  assert(JSON.stringify(await users()) === JSON.stringify([FIRST]), "the first prompt ran twice");
  results.push("2.5 s later: still one turn, the second prompt still staged (it drains like any staged prompt)");
  return results;
}

if (import.meta.main) {
  const keep = process.env.LUCID_DEMO_KEEP === "1";
  const port = Number(process.env.LUCID_DEMO_PORT ?? 7852);
  let engine: ChildProcess | null = null;
  let base = process.env.LUCID_DEMO_URL ?? "";
  try {
    if (!base) {
      log(`starting the isolated QA engine on ${port}`);
      engine = await startEngine(port);
      base = `http://127.0.0.1:${port}/`;
    }
    const origin = new URL(base).origin;
    const results = await verifyHoldDrain(origin, await engineToken(origin));
    for (const r of results) log(`ok  ${r}`);
    console.log("P-HOLDDRAIN.1 passed: prompts staged while a worktree setup ran were released when it succeeded, and the engine ran the first one exactly once with no card, panel or browser open.");
  } catch (e) {
    console.error(`P-HOLDDRAIN.1 FAILED: ${e instanceof Error ? e.message : String(e)}`);
    process.exitCode = 1;
  } finally {
    if (keep && engine) log(`left running: ${base}`);
    else killTree(engine);
  }
}
