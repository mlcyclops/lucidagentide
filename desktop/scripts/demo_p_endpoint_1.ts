// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Increment P-ENDPOINT.1 (ADR-0789) - a held lane's calls back follow its engine to a new port.
//
// Drives the REAL engine (desktop/dev.ts) twice over one data root, with the REAL lucid-holder binary and the house
// fake ACP agent behind the lane (demo_fake_omp.ts). A "[drain]" prompt makes the agent call the engine's interject
// drain exactly as the lane's interject extension does (engineFetch with the URL the engine handed it) and report
// the HTTP status in its reply:
//   [1] engine A on port 7839 spawns a held lane; its call back answers 200, and the endpoint file names 7839
//   [2] engine A is killed (a crash, an update's kill, a closed window's kill)
//   [3] engine B boots on the same data root with PORT=0 (another port, as when the default is busy) and takes the
//       lane back; the endpoint file now names B's port
//   [4] the SAME agent process calls back again: before P-ENDPOINT.1 it called 7839, where nothing listens, and
//       reported a connection error; now it reaches engine B and B's channel proof verifies (200)
//   [5] stopping the lane ends the holder and the agent
//
// Run with: bun run desktop/scripts/demo_p_endpoint_1.ts   (needs `bun run build-holder` in desktop/ first)

import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { findEngine } from "../../harness/launcher/hub_tui.ts";
import { readEnginePort } from "../../harness/omp/engine_endpoint.ts";
import { holderBinary, type HeldLaneRecord } from "../lane_holder.ts";
import { buildFakeOmp, isolatedHome } from "./demo_fake_omp.ts";

function assert(cond: unknown, msg: string): void {
  if (!cond) throw new Error(`FAIL: ${msg}`);
  console.log(`  \u2713 ${msg}`);
}
const sleep = Bun.sleep;
const alive = (pid: number) => { try { process.kill(pid, 0); return true; } catch { return false; } };

console.log("== ADR-0789 P-ENDPOINT.1: a held lane's calls back follow its engine to a new port ==\n");

const PORT_A = 7839; // this increment's assigned QA port
const bin = holderBinary();
if (!bin) throw new Error("lucid-holder is not built: run `bun run build-holder` in desktop/ first");
const repo = join(import.meta.dir, "..", "..");
const dataRoot = mkdtempSync(join(tmpdir(), "lucid-endpoint1-"));
const home = mkdtempSync(join(tmpdir(), "lucid-endpoint1-home-"));
const ws = mkdtempSync(join(tmpdir(), "lucid-endpoint1-ws-"));
const fakeOmp = buildFakeOmp(dataRoot, repo);
const env = { ...process.env, LUCID_DATA_ROOT: dataRoot, ...isolatedHome(home), LUCID_OMP_BIN: fakeOmp, LUCID_HOLDER_BIN: bin };
const holders = join(dataRoot, "lane-holders");
const endpointFile = join(holders, "engine-endpoint.json");
const record = (): HeldLaneRecord | null => {
  try {
    const f = readdirSync(holders).find((n) => n.endsWith(".lane.json"));
    return f ? JSON.parse(readFileSync(join(holders, f), "utf8")) as HeldLaneRecord : null;
  } catch { return null; }
};

type Api = (path: string, body?: Record<string, unknown>) => Promise<Record<string, unknown>>;
interface Engine { proc: Bun.Subprocess; port: number; api: Api }

async function boot(tag: string, port: number): Promise<Engine> {
  const proc = Bun.spawn(["bun", join(repo, "desktop", "dev.ts")], { cwd: repo, env: { ...env, PORT: String(port) }, stdout: "ignore", stderr: "ignore" });
  let engine = null;
  for (let i = 0; i < 300 && !engine; i++) {
    const found = await findEngine({ LUCID_DATA_ROOT: dataRoot }, home);
    if (found && (port === 0 || found.port === port)) engine = found;
    else await sleep(200);
  }
  if (!engine) throw new Error(`engine ${tag} did not come up`);
  const e = engine;
  const api: Api = async (path, body) => {
    const res = await fetch(`http://127.0.0.1:${e.port}${path}`, {
      method: body ? "POST" : "GET",
      headers: { "x-lucid-token": e.token, ...(body ? { "content-type": "application/json" } : {}) },
      ...(body ? { body: JSON.stringify(body) } : {}),
    });
    const parsed = await res.json() as { data?: unknown };
    return (parsed.data ?? parsed) as Record<string, unknown>;
  };
  return { proc, port: e.port, api };
}

/** Wait until the lane is idle (a new or taken-back lane waits for input; one whose turn finished is done). */
async function waitIdle(e: Engine, laneId: string): Promise<boolean> {
  for (let i = 0; i < 300; i++) {
    const lanes = (await e.api("/api/fleet/status")).lanes;
    const lane = Array.isArray(lanes) ? lanes.find((l) => l && typeof l === "object" && l.id === laneId) : undefined;
    if (lane?.status === "awaiting-input" || lane?.status === "done") return true;
    await sleep(100);
  }
  return false;
}

/** Send `text` to the lane and return the agent's reply once the turn settles. */
async function ask(e: Engine, laneId: string, text: string): Promise<string> {
  const replies = async () => ((await e.api(`/api/fleet/transcript?laneId=${laneId}`)).turns as { role: string; text: string }[] | undefined ?? []).filter((t) => t.role === "assistant");
  const before = (await replies()).length;
  // The prompt streams NDJSON until the turn ends; the transcript is read instead.
  void e.api("/api/fleet/prompt", { laneId, text }).catch(() => {});
  for (let i = 0; i < 300; i++) {
    const now = await replies();
    if (now.length > before) return now.at(-1)!.text;
    await sleep(100);
  }
  throw new Error(`no reply to "${text}"`);
}

let a: Engine | null = null;
let b: Engine | null = null;
try {
  console.log(`[1] engine A on port ${PORT_A}: a held lane calls back`);
  a = await boot("A", PORT_A);
  assert(readEnginePort(endpointFile) === PORT_A, `the endpoint file names engine A's port ${PORT_A}`);
  const spawned = await a.api("/api/fleet/spawn", { cwd: ws, name: "held" });
  const laneId = String((spawned.lane as { id: string }).id);
  assert(spawned.ok === true && /^lane-[0-9a-f]{8}$/.test(laneId), `lane ${laneId} spawned`);
  const rec0 = record();
  assert(!!rec0 && alive(rec0.pid) && alive(rec0.childPid), `its agent runs under holder pid ${rec0?.pid} (agent pid ${rec0?.childPid})`);
  assert(await waitIdle(a, laneId), "the lane is ready");
  const first = await ask(a, laneId, "[drain] before the restart");
  assert(first.includes("(engine callback: 200)"), `the lane's call back reaches engine A: ${first.slice(first.indexOf("(engine callback"))}`);

  console.log("\n[2] engine A is killed");
  a.proc.kill("SIGKILL");
  await a.proc.exited;
  assert(true, `engine A exited (${a.proc.exitCode ?? a.proc.signalCode})`);
  assert(alive(rec0!.pid) && alive(rec0!.childPid), "holder and agent are still running");

  console.log("\n[3] engine B boots with PORT=0 and takes the lane back");
  b = await boot("B", 0);
  assert(b.port !== PORT_A, `engine B is on another port (${b.port})`);
  assert(readEnginePort(endpointFile) === b.port, `the endpoint file now names engine B's port ${b.port}`);
  assert(await waitIdle(b, laneId), `lane ${laneId} is back on engine B`);
  assert(record()?.childPid === rec0!.childPid, "the same agent process, never restarted");

  console.log("\n[4] the same agent calls back again");
  const second = await ask(b, laneId, "[drain] after the restart");
  assert(second.includes("(engine callback: 200)"), `the call goes to engine B on ${b.port}, not to the dead port ${PORT_A}, and B's proof verifies: ${second.slice(second.indexOf("(engine callback"))}`);

  console.log("\n[5] stopping the lane ends the holder and the agent");
  await b.api("/api/fleet/stop", { laneId });
  for (let i = 0; i < 200 && (alive(rec0!.pid) || alive(rec0!.childPid)); i++) await sleep(50);
  assert(!alive(rec0!.pid) && !alive(rec0!.childPid), "holder and agent ended");
  console.log("\nP-ENDPOINT.1 demo passed - a held lane reaches its engine on whatever port it came back on.");
} finally {
  for (const e of [a, b]) { if (e) { try { e.proc.kill("SIGKILL"); await e.proc.exited; } catch { /* gone */ } } }
  const left = record();
  if (left) { try { process.kill(left.pid); } catch { /* gone */ } }
  for (const d of [dataRoot, home, ws]) { try { rmSync(d, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }); } catch { /* still held */ } }
}
