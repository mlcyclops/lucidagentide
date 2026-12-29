// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// A scheduled job never opens a session another running engine has open. REAL dev.ts engines on one home and data
// folder, without lane holders. X brings the job's lane back, which it publishes at once, and Y, a `lucid job wake`
// engine asked to run the same job, leaves the session alone until X has ended. An engine the lucid CLI started stops
// the lane it brought back once the run has ended, so the session is not open there and another engine runs the job.
// omp is a stand-in that keeps its sessions on disk (harness/mcp/testing/fake_session_omp.ts). Home and data folder
// are temporary.

import { afterEach, expect, test } from "bun:test";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { discoveryDir, listDiscoveries } from "./engine_discovery.ts";
import { isolatedHome } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const cleanup: (() => unknown)[] = [];
afterEach(async () => { for (const c of cleanup.splice(0).reverse()) await c(); });

/** An `omp` program under `root` that runs the stand-in. On Windows the repository's own shim does. */
function standIn(root: string): string {
  const run = `await import(${JSON.stringify(pathToFileURL(join(REPO, "harness", "mcp", "testing", "fake_session_omp.ts")).href)});\n`;
  if (process.platform === "win32") {
    const bin = join(root, "node_modules", ".bin");
    const dist = join(root, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist");
    for (const folder of [bin, dist]) mkdirSync(folder, { recursive: true });
    for (const name of ["omp.exe", "omp.bunx"]) copyFileSync(join(REPO, "node_modules", ".bin", name), join(bin, name));
    writeFileSync(join(dist, "cli.js"), run);
    return join(bin, "omp.exe");
  }
  const omp = join(root, "omp");
  writeFileSync(omp, `#!${process.execPath}\n${run}`);
  chmodSync(omp, 0o755);
  return omp;
}

interface Data { id?: string; lane?: { id: string }; jobs?: { lastOutcome?: string; history: { startedAt: number; endedAt?: number; note?: string }[] }[] }
interface Engine { proc: Bun.Subprocess; port: number; token: string; call: (path: string, body?: unknown) => Promise<Data> }

/** A home, a data folder and a job whose lane does not run, for engines started with `boot`. */
function world() {
  const root = mkdtempSync(join(tmpdir(), "lucid-elsewhere-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  const [home, data, ws] = ["home", "data", "ws"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string];
  const log = join(root, "omp.log");
  writeFileSync(log, "");
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  Object.assign(env, isolatedHome(home), { PORT: "0", LUCID_DATA_ROOT: data, LUCID_OMP_BIN: standIn(root), LUCID_JOB_OS_TASKS: "0", LUCID_LANE_HOLDERS: "0", LEAN_LOG: log,
    // Without bwrap on PATH: its sandbox hides the stand-in when the temp folder is under /tmp.
    ...(process.platform === "win32" ? {} : { PATH: root }),
  });

  /** A real engine, up once it has published its token file. */
  async function boot(more: Record<string, string> = {}): Promise<Engine> {
    const proc = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env: { ...env, ...more }, stdin: "ignore", stdout: "ignore", stderr: "inherit" });
    cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
    // Another process writes the file: there is no event to await.
    for (const deadline = Date.now() + 60_000; Date.now() < deadline && proc.exitCode === null; await Bun.sleep(100)) {
      const mine = listDiscoveries(discoveryDir({ LUCID_DATA_ROOT: data }, home)).find((f) => f.discovery.pid === proc.pid);
      if (!mine) continue;
      const { port, token } = mine.discovery;
      const call = async (path: string, body?: unknown): Promise<Data> => {
        const res = await fetch(`http://127.0.0.1:${port}${path}`, { ...(body ? { method: "POST", body: JSON.stringify(body) } : {}), headers: { "content-type": "application/json", "x-lucid-token": token } });
        const reply: { ok: boolean; data?: Data } = await res.json();
        expect(reply.ok).toBe(true);
        return reply.data ?? {};
      };
      return { proc, port, token, call };
    }
    throw new Error(`the engine did not come up (exit=${proc.exitCode})`);
  }
  /** Run the job now on `engine` and return its row once the run has ended or is waiting. */
  async function run(engine: Engine, id: string) {
    const before = (await engine.call("/api/jobs")).jobs![0]!.history[0]?.startedAt;
    await engine.call("/api/jobs/run", { id });
    // The run is detached from the request, in another process: there is no event to await.
    for (const deadline = Date.now() + 30_000; Date.now() < deadline; await Bun.sleep(100)) {
      const job = (await engine.call("/api/jobs")).jobs![0]!;
      const row = job.history[0];
      if (row && row.startedAt !== before && row.endedAt !== undefined) return job;
    }
    throw new Error("the run did not end");
  }
  const opens = (): number => readFileSync(log, "utf8").split("\n").filter((l) => /"event":"session\/(load|resume)"/.test(l)).length;
  /** Make a lane on `engine`, remove it, and arm nothing: the job that names it, run only by hand. */
  async function makeJob(engine: Engine): Promise<string> {
    const lane = (await engine.call("/api/fleet/spawn", { cwd: ws, name: "Night" })).lane!;
    await engine.call("/api/fleet/remove", { laneId: lane.id });
    return (await engine.call("/api/jobs", { name: "nightly", prompt: "run", target: { name: "Night", cwd: ws, laneId: lane.id }, cron: "0 2 * * *" })).id!;
  }
  return { boot, run, opens, makeJob };
}

test.each(["SIGTERM", "SIGKILL"] as const)("a job waits while another engine has its session open, and runs once that engine has ended (%s)", async (signal) => {
  const { boot, run, opens, makeJob } = world();
  const x = await boot();
  const id = await makeJob(x);
  expect((await run(x, id)).lastOutcome).toBe("ok"); // X has brought the lane back, on its recorded session
  expect(opens()).toBe(1);

  const y = await boot({ LUCID_ENGINE_WAKE_SPAWNED: "1" });
  const waited = await run(y, id);
  expect([waited.lastOutcome, waited.history[0]!.note]).toEqual(["waiting", "another LUCID has the agent's session open; the run starts when it is closed there"]);
  expect(opens()).toBe(1);

  x.proc.kill(signal);
  await x.proc.exited;
  expect((await run(y, id)).lastOutcome).toBe("ok");
  expect(opens()).toBe(2);
}, 180_000);

test("a job run in an engine the lucid CLI started leaves its session free: another engine runs it while that one lives", async () => {
  const { boot, run, opens, makeJob } = world();
  const c = await boot({ LUCID_CLI_SPAWNED: "1" });
  // The terminal session: a live process attached as the engine's client, so the engine stays.
  const session = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 1000)"], { stdio: ["ignore", "ignore", "ignore"] });
  cleanup.push(async () => { session.kill("SIGKILL"); await session.exited; });
  const attached = await fetch(`http://127.0.0.1:${c.port}/api/cli/attach`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": c.token }, body: JSON.stringify({ pid: session.pid }) });
  expect(attached.status).toBe(200);
  const id = await makeJob(c);
  expect((await run(c, id)).lastOutcome).toBe("ok");

  const x = await boot();
  expect((await run(x, id)).lastOutcome).toBe("ok");
  expect(c.proc.exitCode).toBeNull();
  expect(opens()).toBe(2);
}, 180_000);
