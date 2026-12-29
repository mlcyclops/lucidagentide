// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-R014 against a REAL booted dev.ts engine: its token file and nonce record lie in ~/.lucid-engine and nowhere in
// its data folder, both go when it ends, and an engine that cannot publish them ends only when the lucid CLI started it
// for itself. The page at GET / of an engine the lucid CLI started holds no token. An engine the lucid CLI started has
// no lane holders: the endpoint file of the data folder stays with the engine that has them. A `lucid job wake` engine
// has them unless LUCID_LANE_HOLDERS=0, that file names another engine that runs, or another engine lists the session
// of a held lane, and a data folder has one such engine. Home and data folder are temporary.

import { afterEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { endpointPath, ENDPOINT_ENV, readEnginePort } from "../harness/omp/engine_endpoint.ts";
import { discoveryDir, discoveryPath, engineFilesDir, listDiscoveries, readDiscovery } from "./engine_discovery.ts";
import { holderBinary, type HeldLaneRecord } from "./lane_holder.ts";
import { otherEnginesSessions } from "./live_sessions.ts";
import { buildFakeOmp, isolatedHome, POSIX_MODES, POSIX_SIGNALS } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const cleanup: (() => unknown)[] = [];
afterEach(async () => { for (const c of cleanup.splice(0).reverse()) await c(); });

interface Home { root: string; home: string; data: string }
function newHome(): Home {
  const root = mkdtempSync(join(tmpdir(), "lucid-token-folder-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  const [home, data] = ["home", "data"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string];
  return { root, home, data };
}

/** Start an engine on `h`; `up` resolves once it answers /api/health and throws when it ends before that. */
function boot(h: Home, more: Record<string, string> = {}) {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  const probe = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
  const port = probe.port!;
  probe.stop(true);
  Object.assign(env, isolatedHome(h.home), { PORT: String(port), LUCID_DATA_ROOT: h.data, LUCID_OMP_BIN: join(h.root, "no-omp"), LUCID_JOB_OS_TASKS: "0", ...more });
  const proc = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
  let err = "";
  const drained = (async () => { const d = new TextDecoder(); for await (const c of proc.stderr) err += d.decode(c, { stream: true }); })();
  const out = new Response(proc.stdout).text();
  const up = async (): Promise<void> => {
    const deadline = Date.now() + 60_000;
    while (Date.now() < deadline && proc.exitCode === null) {
      try { if ((await fetch(`http://127.0.0.1:${port}/api/health`)).ok) return; } catch { /* not listening yet */ }
      await Bun.sleep(200); // a real engine boots: there is no event to await
    }
    throw new Error(`the engine did not come up (exit=${proc.exitCode}):\n${err.slice(-2000)}`);
  };
  return { proc, port, up, out, err: async () => { if (proc.exitCode !== null) await drained; return err; } };
}

/** The UI token of the engine on `port`, from its discovery file. */
const uiToken = (h: Home, port: number): string => readDiscovery(discoveryPath(discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home), port))!.token;

test("an engine writes its token files into ~/.lucid-engine alone, and removes them and their folder on SIGTERM", async () => {
  const h = newHome();
  const e = boot(h);
  await e.up();
  const dir = discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home);
  expect(readdirSync(h.data).filter((n) => n.startsWith("engine-"))).toEqual([]);
  const files = [`engine-discovery-${e.port}.json`, `engine-nonce-${e.port}.json`];
  expect(readdirSync(dir).sort()).toEqual(files);
  if (POSIX_MODES) {
    for (const d of [engineFilesDir(h.home), dir]) expect(statSync(d).mode & 0o777).toBe(0o700);
    for (const f of files) expect(statSync(join(dir, f)).mode & 0o777).toBe(0o600);
  }
  if (!POSIX_SIGNALS) return;
  e.proc.kill("SIGTERM");
  await e.proc.exited;
  expect(existsSync(dir)).toBe(false);
}, 90_000);

test("an engine the lucid CLI started for itself exits with 1 when the folder cannot be made, and names it", async () => {
  const h = newHome();
  writeFileSync(engineFilesDir(h.home), "");
  const e = boot(h, { LUCID_CLI_SPAWNED: "1" });
  expect(await e.proc.exited).toBe(1);
  expect(await e.err()).toContain(engineFilesDir(h.home));
}, 90_000);

test("any other engine keeps running when the folder cannot be made", async () => {
  const h = newHome();
  writeFileSync(engineFilesDir(h.home), "");
  const e = boot(h);
  await e.up();
  expect(e.proc.exitCode).toBeNull();
  expect(await e.err()).toContain(engineFilesDir(h.home));
}, 90_000);

test.each([false, true])("with a link in the folder's place nothing is written through it (nonce folder named: %p)", async (named) => {
  const h = newHome();
  const [target, shared] = [join(h.root, "elsewhere"), join(h.root, "shared")];
  mkdirSync(target);
  symlinkSync(target, engineFilesDir(h.home), "junction");
  const e = boot(h, named ? { LUCID_DISCOVERY_NONCE_DIR: shared } : {});
  await e.up();
  expect(readdirSync(target)).toEqual([]);
  if (named) expect(readdirSync(shared)).toEqual([`engine-nonce-${e.port}.json`]);
}, 90_000);

/** GET / of a new engine started with `more`, and the UI token from its discovery file. */
async function page(more: Record<string, string>): Promise<{ html: string; token: string }> {
  const h = newHome();
  const e = boot(h, more);
  await e.up();
  const res = await fetch(`http://127.0.0.1:${e.port}/`);
  expect(res.status).toBe(200);
  return { html: await res.text(), token: uiToken(h, e.port) };
}

/** The env the engine on `port` gives a terminal session of this process. */
async function attachEnv(h: Home, port: number): Promise<Record<string, string>> {
  const res = await fetch(`http://127.0.0.1:${port}/api/cli/attach`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": uiToken(h, port) }, body: JSON.stringify({ pid: process.pid }) });
  expect(res.status).toBe(200);
  const reply: { env: Record<string, string> } = await res.json();
  return reply.env;
}

test.each(["LUCID_CLI_SPAWNED", "LUCID_TUI_SPAWNED"])("an engine started with %s=1 leaves the endpoint file to the engine with the lane holders", async (mark) => {
  const h = newHome();
  const holders = { LUCID_HOLDER_BIN: process.execPath }; // any existing file turns lane holders on; no lane starts here
  const a = boot(h, holders);
  await a.up();
  const file = endpointPath(join(h.data, "lane-holders"));
  expect(readEnginePort(file)).toBe(a.port);
  const b = boot(h, { ...holders, [mark]: "1" });
  await b.up();
  expect(readEnginePort(file)).toBe(a.port);
  expect((await attachEnv(h, b.port))[ENDPOINT_ENV]).toBeUndefined();
  expect((await attachEnv(h, a.port))[ENDPOINT_ENV]).toBe(file);
  b.proc.kill("SIGTERM");
  await b.proc.exited;
  expect(readEnginePort(file)).toBe(a.port);
}, 180_000);

test.each([["1", true], ["0", false]])("a wake engine started with LUCID_LANE_HOLDERS=%s writes the endpoint file: %p", async (holders, writes) => {
  const h = newHome();
  const e = boot(h, { LUCID_HOLDER_BIN: process.execPath, LUCID_ENGINE_WAKE_SPAWNED: "1", LUCID_LANE_HOLDERS: holders });
  await e.up();
  expect(readEnginePort(endpointPath(join(h.data, "lane-holders")))).toBe(writes ? e.port : null);
}, 90_000);

test("a wake engine leaves the endpoint file of another engine that runs; once that one is killed, the next wake engine writes its own port", async () => {
  const h = newHome();
  const holders = { LUCID_HOLDER_BIN: process.execPath }; // any existing file turns lane holders on; no lane starts here
  const other = boot(h, holders);
  await other.up();
  const file = endpointPath(join(h.data, "lane-holders"));
  expect(readEnginePort(file)).toBe(other.port);
  const wake = { ...holders, LUCID_ENGINE_WAKE_SPAWNED: "1" };
  const beside = boot(h, wake);
  await beside.up();
  expect(readEnginePort(file)).toBe(other.port);
  beside.proc.kill("SIGTERM");
  await beside.proc.exited;
  expect(readEnginePort(file)).toBe(other.port);
  other.proc.kill("SIGKILL");
  await other.proc.exited;
  const next = boot(h, wake);
  await next.up();
  expect(readEnginePort(file)).toBe(next.port);
}, 180_000);

const HOLDER = holderBinary();

test.skipIf(!HOLDER)("a wake engine has no lane holders while another engine lists a held lane's session, endpoint file or not", async () => {
  const h = newHome();
  const bin = join(h.root, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 }); // a stand-in, so the fake omp can read bun and this checkout
  const holders = { LUCID_HOLDER_BIN: HOLDER!, LUCID_OMP_BIN: buildFakeOmp(join(h.root, "shim"), REPO), PATH: [bin, dirname(process.execPath), process.env.PATH].join(delimiter) };
  const other = boot(h, holders);
  await other.up();
  const spawned = await fetch(`http://127.0.0.1:${other.port}/api/fleet/spawn`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": uiToken(h, other.port) }, body: JSON.stringify({ cwd: h.root, name: "held" }) });
  const reply: { data: { lane: { id: string } } } = await spawned.json();
  const file = join(h.data, "lane-holders", `${reply.data.lane.id}.lane.json`);
  const held = (): HeldLaneRecord => JSON.parse(readFileSync(file, "utf8"));
  // The holder outlives its engine by design: end this test's own one and its agent.
  cleanup.push(() => { for (const pid of [held().pid, held().childPid]) try { process.kill(pid, "SIGKILL"); } catch { /* ended */ } });
  rmSync(endpointPath(join(h.data, "lane-holders"))); // as an engine that writes none
  // The engine publishes its sessions at its next beat, in another process: there is no event to await.
  const listed = () => otherEnginesSessions(join(h.home, ".omp", "agent", "lucid-live-sessions")).has(held().sessionId!);
  for (const deadline = Date.now() + 35_000; !listed() && Date.now() < deadline; ) await Bun.sleep(200);
  expect(listed()).toBe(true);
  const before = readFileSync(file, "utf8");
  const wake = boot(h, { ...holders, LUCID_ENGINE_WAKE_SPAWNED: "1" });
  await wake.up();
  wake.proc.kill("SIGKILL");
  expect(await wake.out).toContain("[fleet] lane holders off (another engine runs the held lanes)");
  expect(readFileSync(file, "utf8")).toBe(before);
  expect(existsSync(endpointPath(join(h.data, "lane-holders")))).toBe(false);
}, 180_000);

/** Resolves true once `e` has published its token file, false once it has ended without. */
async function published(h: Home, e: ReturnType<typeof boot>): Promise<boolean> {
  const dir = discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home);
  // Another process writes the file or ends: there is no event to await.
  for (const deadline = Date.now() + 60_000; Date.now() < deadline; await Bun.sleep(100)) {
    if (listDiscoveries(dir).some((f) => f.discovery.pid === e.proc.pid)) return true;
    if (e.proc.exitCode !== null) return false;
  }
  throw new Error(`the engine neither published nor ended:\n${(await e.err()).slice(-2000)}`);
}

test("of two wake engines on one data folder one stays and the other exits with 48; once it has ended, the next starts", async () => {
  const h = newHome();
  const wake = { LUCID_ENGINE_WAKE_SPAWNED: "1", PORT: "0" };
  const both = [boot(h, wake), boot(h, wake)];
  const up = await Promise.all(both.map((e) => published(h, e)));
  expect(up.toSorted()).toEqual([false, true]);
  const stays = both[up.indexOf(true)]!, ends = both[up.indexOf(false)]!;
  expect(await ends.proc.exited).toBe(48);
  expect(await ends.err()).toContain("`lucid job wake` engine already runs on this data folder");
  expect(stays.proc.exitCode).toBeNull();
  stays.proc.kill("SIGKILL");
  await stays.proc.exited;
  expect(await published(h, boot(h, wake))).toBe(true);
}, 180_000);

test("an engine without holders leaves a lane another engine's holder runs alone: a job on it waits, and its newest session is not resumed", async () => {
  const h = newHome();
  const [laneId, sessionId, earlier] = ["lane-0123abcd", "0198c0de-0000-7000-8000-000000000001", "0198c0de-0000-7000-8000-000000000000"];
  mkdirSync(join(h.data, "lane-holders"));
  // The record of a held lane whose holder is a live process: this one.
  writeFileSync(join(h.data, "lane-holders", `${laneId}.lane.json`), JSON.stringify({ pid: process.pid, childPid: 0 }));
  mkdirSync(join(h.home, ".omp"), { recursive: true });
  const row = (id: string) => `${JSON.stringify({ at: Date.now(), laneId, name: "Night", cwd: h.root, sessionId: id, event: "spawn" })}\n`;
  writeFileSync(join(h.home, ".omp", "lucid-fleet-lanes.jsonl"), row(earlier) + row(sessionId)); // the lane holds the newest
  const e = boot(h, { LUCID_ENGINE_WAKE_SPAWNED: "1", LUCID_LANE_HOLDERS: "0" }); // the second start of a wake
  await e.up();
  interface Data { id?: string; jobs?: { lastOutcome?: string }[]; lanes?: unknown[]; error?: string; reason?: string }
  const call = async (path: string, body?: unknown): Promise<{ status: number; ok: boolean; data: Data }> => {
    const res = await fetch(`http://127.0.0.1:${e.port}${path}`, { ...(body ? { method: "POST", body: JSON.stringify(body) } : {}), headers: { "content-type": "application/json", "x-lucid-token": uiToken(h, e.port) } });
    const reply: { ok: boolean; data?: Data } = await res.json();
    return { status: res.status, ok: reply.ok, data: reply.data ?? {} };
  };
  const made = await call("/api/jobs", { name: "nightly", prompt: "run", target: { name: "Night", cwd: h.root, laneId }, cron: "0 2 * * *" });
  expect((await call("/api/jobs/run", { id: made.data.id })).ok).toBe(true);
  let outcome: string | undefined;
  // The run is detached from the request, in another process: there is no event to await.
  for (const deadline = Date.now() + 30_000; !outcome && Date.now() < deadline; await Bun.sleep(100)) {
    outcome = (await call("/api/jobs")).data.jobs?.[0]?.lastOutcome;
  }
  expect(outcome).toBe("waiting");

  const held = 'running in agent "Night"';
  expect((await call("/api/recovery/resume", { sessionId })).data.error).toContain(held);
  expect((await call("/api/session/load", { id: sessionId })).status).toBe(409);
  // Refused before a worktree is made: h.root is no repository, so that step would answer otherwise.
  expect((await call("/api/fleet/spawn", { cwd: h.root, sessionId, worktree: true })).data.reason).toContain(held);
  expect((await call("/api/session/delete", { id: earlier })).data.error).not.toContain(held);
  expect((await call("/api/fleet/status")).data.lanes).toEqual([]);
}, 90_000);

test.each(["LUCID_CLI_SPAWNED", "LUCID_TUI_SPAWNED"])("the page of an engine started with %s=1 holds no UI token", async (name) => {
  const { html, token } = await page({ [name]: "1" });
  expect(html).toContain("</head>");
  expect(html).not.toContain('name="lucid-token"');
  expect(html).not.toContain(token);
}, 90_000);
