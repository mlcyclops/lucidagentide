// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The REAL engine (desktop/dev.ts) on a private port behind a plain TCP forwarder on the public one: everything it
// gives out (child environment, discovery and endpoint files, the last-session file, the page's own address) must name
// the public port, and calls back must arrive through the forwarder. The agent is the house fake ACP agent; its
// "[drain]" prompt calls the engine back exactly as a lane's extension does. Home, data root and workspace are
// temporary folders. The held-lane test needs lucid-holder (`bun run build-holder` in desktop/).

import { afterEach, describe, expect, test } from "bun:test";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { type AddressInfo, connect, createServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { readEnginePort } from "../harness/omp/engine_endpoint.ts";
import { readDiscovery, readNonceRecord } from "./engine_discovery.ts";
import { holderBinary, type HeldLaneRecord } from "./lane_holder.ts";
import { buildFakeOmp, isolatedHome } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const HOLDER = holderBinary();
const BOOT_MS = 60_000;

const cleanup: (() => unknown)[] = [];
afterEach(async () => { while (cleanup.length) await cleanup.pop()!(); });

/** Wait for `probe` to give a value; the deadline only turns a hang into a failure. */
async function until<T>(what: string, probe: () => T | null | undefined | false | Promise<T | null | undefined | false>, ms = 30_000): Promise<T> {
  for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(25)) {
    const v = await probe();
    if (v) return v;
  }
  throw new Error(`timed out waiting for ${what}`);
}

interface Forwarder { port: number; target: number; seen: string }
/** A TCP forwarder that knows nothing of HTTP. `seen` is every byte clients sent through it. */
async function forwarder(): Promise<Forwarder> {
  const f: Forwarder = { port: 0, target: 0, seen: "" };
  const open = new Set<Socket>();
  const srv = createServer((client) => {
    const engine = connect(f.target, "127.0.0.1");
    for (const [from, to] of [[client, engine], [engine, client]] as const) {
      open.add(from);
      from.on("error", () => to.destroy());
      from.on("close", () => { open.delete(from); to.destroy(); });
      from.pipe(to);
    }
    client.on("data", (d) => { f.seen += d.toString("latin1"); });
  });
  await new Promise<void>((done) => srv.listen(0, "127.0.0.1", done));
  f.port = (srv.address() as AddressInfo).port;
  cleanup.push(() => { for (const s of open) s.destroy(); srv.close(); });
  return f;
}

interface Home { root: string; data: string; home: string; ws: string; env: Record<string, string> }
function newHome(): Home {
  const root = mkdtempSync(join(tmpdir(), "lucid-public-port-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  const [data, home, ws] = ["data", "home", "ws"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string];
  const settings = join(data, "gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: ws }));
  // Each start of the fake omp leaves the environment it was given in a file of its own.
  const omp = buildFakeOmp(join(root, "shim"), REPO, `require("node:fs").writeFileSync(${JSON.stringify(join(root, "child-"))} + process.pid + ".json", JSON.stringify({ argv: process.argv.slice(2), env: process.env }));`);
  // A bwrap that never works: the agent then runs uncontained on every host, as on a Linux without bwrap. Inside one
  // the fake omp would not see this checkout or bun.
  const bin = join(root, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  Object.assign(env, isolatedHome(home), {
    LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0",
    // As the app starts it, and as LUCID Creator: every address the engine can hand to an agent is there.
    LUCID_BUILD_FLAVOR: "creator", LUCID_MAIN_TOKEN: randomBytes(32).toString("hex"), LUCID_MAIN_PID: String(process.pid),
    ...(HOLDER ? { LUCID_HOLDER_BIN: HOLDER } : {}),
  });
  const path = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  env[path] = [bin, dirname(process.execPath), env[path]].join(delimiter);
  return { root, data, home, ws, env };
}

interface Engine { proc: Bun.Subprocess<"ignore", "pipe", "pipe">; bound: number; given: number; token: string }
/** Start an engine on a port the OS picks and wait for the line it prints once it is up. */
async function boot(h: Home, publicPort: number | null): Promise<Engine> {
  const proc = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env: { ...h.env, PORT: "0", ...(publicPort === null ? {} : { LUCID_PUBLIC_PORT: String(publicPort) }) }, stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
  let out = "";
  let err = "";
  const drain = async (s: ReadableStream<Uint8Array>, add: (t: string) => void): Promise<void> => { const d = new TextDecoder(); for await (const c of s) add(d.decode(c, { stream: true })); };
  void drain(proc.stdout, (t) => { out += t; });
  void drain(proc.stderr, (t) => { err += t; });
  const up = publicPort === null ? /→ http:\/\/localhost:(\d+)\n/ : /listening on private port (\d+), given out as \d+\n/;
  const bound = await until("the engine", () => { if (proc.exitCode !== null) throw new Error(`the engine exited: ${err}`); return Number(up.exec(out)?.[1]); }, BOOT_MS);
  const given = publicPort ?? bound;
  if (publicPort !== null) expect(out).toContain(`→ http://localhost:${given}\n`);
  const token = readDiscovery(join(h.data, `engine-discovery-${given}.json`))?.token;
  if (!token) throw new Error(`no discovery file for port ${given}`);
  return { proc, bound, given, token };
}

async function api(e: Engine, path: string, body?: unknown): Promise<any> {
  const res = await fetch(`http://127.0.0.1:${e.given}${path}`, { method: body ? "POST" : "GET", headers: { "x-lucid-token": e.token, ...(body ? { "content-type": "application/json" } : {}) }, ...(body ? { body: JSON.stringify(body) } : {}) });
  const parsed = await res.json() as { data?: unknown };
  return parsed.data ?? parsed;
}

/** One master chat turn, read to the end of its stream. */
async function chat(e: Engine, text: string): Promise<string> {
  const res = await fetch(`http://127.0.0.1:${e.given}/api/chat`, { method: "POST", headers: { "x-lucid-token": e.token, "content-type": "application/json" }, body: JSON.stringify({ text }) });
  expect(res.status).toBe(200);
  return res.text();
}

/** The environment of the omp the engine started for the chat. */
function agentEnv(h: Home): Record<string, string> {
  const runs = readdirSync(h.root).filter((f) => f.startsWith("child-")).map((f) => JSON.parse(readFileSync(join(h.root, f), "utf8")) as { env: Record<string, string> });
  const hit = runs.find((r) => r.env.LUCID_INTERJECT_TARGET);
  if (!hit) throw new Error("no agent was started");
  return hit.env;
}

/** Every file the engine left, as path and text. */
function files(dir: string): { path: string; text: string }[] {
  return readdirSync(dir, { recursive: true, encoding: "utf8" }).map((f) => join(dir, f)).filter((p) => { try { return statSync(p).isFile(); } catch { return false; } }).map((path) => ({ path, text: readFileSync(path, "latin1") }));
}

/** The loopback addresses in `text`, as ports. */
const loopbackPorts = (text: string): number[] => [...text.matchAll(/(?:127\.0\.0\.1|localhost):(\d+)/g)].map((m) => Number(m[1]));

/** What an engine given out as `port` hands to its agent and writes to disk. */
function expectEverythingNames(h: Home, port: number): void {
  const env = agentEnv(h);
  const urls = Object.entries(env).filter(([k, v]) => k.startsWith("LUCID_") && v.startsWith("http://127.0.0.1:"));
  expect(urls.length).toBe(32);
  expect(urls.filter(([, v]) => new URL(v).port !== String(port))).toEqual([]);
  expect(env.LUCID_DEV_URL).toBe(`http://127.0.0.1:${port}`);
  expect(env.LUCID_SECRET_REQUEST_URL).toBe(`http://127.0.0.1:${port}/api/secret/request`);
  expect(env.LUCID_PUBLIC_PORT).toBeUndefined();
  expect(readDiscovery(join(h.data, `engine-discovery-${port}.json`))?.port).toBe(port);
  expect(readNonceRecord(join(h.data, `engine-nonce-${port}.json`))?.port).toBe(port);
  const manifests = files(h.data).filter((f) => f.text.includes('"controlPlane"'));
  expect(manifests.map((f) => JSON.parse(f.text).controlPlane.port)).toEqual([port]);
}

const status = (port: number, headers: Record<string, string>, method = "GET"): Promise<number> => new Promise((resolve, reject) => {
  const req = request({ host: "127.0.0.1", port, path: "/api/health", method, headers }, (res) => { res.resume(); res.on("end", () => resolve(res.statusCode!)); });
  req.on("error", reject);
  req.end(method === "POST" ? "{}" : undefined);
});

describe("an engine behind a public port", () => {
  test("a chat and its agent's call back go through it, and nothing given out names the private port", async () => {
    const h = newHome();
    const f = await forwarder();
    const e = await boot(h, f.port);
    f.target = e.bound;
    expect(e.bound).not.toBe(f.port);

    expect(await chat(e, "[drain] hello")).toContain("(engine callback: 200)");
    expect(f.seen).toContain("GET /api/interject/pending?");
    expectEverythingNames(h, f.port);
    expect(agentEnv(h).PORT).toBe(String(f.port));
    expect(Object.values(agentEnv(h)).flatMap(loopbackPorts)).not.toContain(e.bound);
    expect(existsSync(join(h.home, ".omp", `lucid-last-session-${f.port}.json`))).toBe(true);
    expect((await api(e, "/api/build-info")).port).toBe(f.port);

    const left = [...files(h.data), ...files(h.home)];
    expect(left.filter((x) => x.path.includes(`-${e.bound}.`) || new RegExp(`"port":\\s*${e.bound}\\b`).test(x.text) || loopbackPorts(x.text).includes(e.bound)).map((x) => x.path)).toEqual([]);
  }, 120_000);

  test("Host and Origin are checked against the public port, also on the private one", async () => {
    const f = await forwarder();
    const e = await boot(newHome(), f.port);
    f.target = e.bound;
    const pub = `127.0.0.1:${f.port}`;
    const priv = `127.0.0.1:${e.bound}`;
    const json = { "content-type": "application/json" };
    for (const port of [f.port, e.bound]) {
      expect(await status(port, { host: pub })).toBe(200);
      expect(await status(port, { host: `localhost:${f.port}` })).toBe(200);
      expect(await status(port, { host: priv })).toBe(403);
      expect(await status(port, { host: "evil.example" })).toBe(403);
      expect(await status(port, { host: pub, origin: `http://${pub}`, ...json }, "POST")).toBe(200);
      expect(await status(port, { host: pub, origin: `http://${priv}`, ...json }, "POST")).toBe(403);
      expect(await status(port, { host: pub, origin: "http://evil.example", ...json }, "POST")).toBe(403);
      expect(await status(port, { host: pub, origin: `http://${pub}`, "content-type": "text/plain" }, "POST")).toBe(403);
    }
  }, 120_000);

  test.skipIf(!HOLDER)("a held lane comes back after a restart on another private port, and its signed calls still arrive", async () => {
    const h = newHome();
    const f = await forwarder();
    const holders = join(h.data, "lane-holders");
    const record = (): HeldLaneRecord | null => {
      try { const n = readdirSync(holders).find((x) => x.endsWith(".lane.json")); return n ? JSON.parse(readFileSync(join(holders, n), "utf8")) as HeldLaneRecord : null; } catch { return null; }
    };
    const alive = (pid: number): boolean => { try { process.kill(pid, 0); return true; } catch { return false; } };
    const lane = async (e: Engine, id: string): Promise<{ status?: string } | undefined> => (await api(e, "/api/fleet/status")).lanes?.find((l: { id: string }) => l.id === id);
    const ask = async (e: Engine, laneId: string, text: string): Promise<string> => {
      await until("the lane to be ready", async () => ["awaiting-input", "done"].includes((await lane(e, laneId))?.status ?? ""));
      const replies = async (): Promise<string[]> => ((await api(e, `/api/fleet/transcript?laneId=${laneId}`)).turns ?? []).filter((t: { role: string }) => t.role === "assistant").map((t: { text: string }) => t.text);
      const before = (await replies()).length;
      const res = await fetch(`http://127.0.0.1:${e.given}/api/fleet/prompt`, { method: "POST", headers: { "x-lucid-token": e.token, "content-type": "application/json" }, body: JSON.stringify({ laneId, text }) });
      await res.text(); // the stream ends with the turn
      return until("the reply", async () => { const now = await replies(); return now.length > before ? now.at(-1) : null; });
    };

    const a = await boot(h, f.port);
    f.target = a.bound;
    expect(readEnginePort(join(holders, "engine-endpoint.json"))).toBe(f.port);
    const id = String((await api(a, "/api/fleet/spawn", { cwd: h.ws, name: "held" })).lane.id);
    const held = await until("the holder record", record);
    // The holder outlives its engine by design: end this test's own one even when an assertion fails.
    cleanup.push(() => { if (alive(held.pid)) process.kill(held.pid); });
    expect(await ask(a, id, "[drain] before")).toContain("(engine callback: 200)");

    a.proc.kill("SIGKILL");
    await a.proc.exited;
    expect(alive(held.childPid)).toBe(true);

    const b = await boot(h, f.port);
    f.target = b.bound;
    f.seen = "";
    expect(readEnginePort(join(holders, "engine-endpoint.json"))).toBe(f.port);
    expect(await ask(b, id, "[drain] after")).toContain("(engine callback: 200)");
    expect(f.seen.toLowerCase()).toContain("x-lucid-channel-mac:");
    expect(record()?.childPid).toBe(held.childPid);

    await api(b, "/api/fleet/stop", { laneId: id });
    await until("the holder and its agent to end", () => !alive(held.pid) && !alive(held.childPid));
  }, 180_000);
});

test("without a public port the engine gives out the port it is bound to", async () => {
  const h = newHome();
  const e = await boot(h, null);
  expect(await chat(e, "[drain] hello")).toContain("(engine callback: 200)");
  expectEverythingNames(h, e.bound);
  expect(agentEnv(h).PORT).toBe("0");
  expect(await status(e.bound, { host: `127.0.0.1:${e.bound}` })).toBe(200);
}, 120_000);
