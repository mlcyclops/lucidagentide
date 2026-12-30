// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The REAL engine (desktop/dev.ts), told by its start line to listen on a socket file or on a private port, behind a
// plain TCP forwarder on the public port: everything it gives out (child environment, discovery and endpoint files, the last-session file, the page's own address) must name
// the public port, and calls back must arrive through the forwarder. The agent is the house fake ACP agent; its
// "[drain]" prompt calls the engine back exactly as a lane's extension does. Home, data root and workspace are
// temporary folders. The held-lane test needs lucid-holder (`bun run build-holder` in desktop/).

import { afterEach, describe, expect, test } from "bun:test";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { type AddressInfo, connect, createServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { readEnginePort } from "../harness/omp/engine_endpoint.ts";
import { discoveryDir, discoveryPath, noncePath, readDiscovery, readNonceRecord } from "./engine_discovery.ts";
import { CHALLENGE_HEADER, type EngineHandoff, engineProof, HANDOFF_ENV, handoffLine } from "./engine_handoff.ts";
import { holderBinary, type HeldLaneRecord } from "./lane_holder.ts";
import { SETTINGS_CHANGE_ROUTE, SETTINGS_TOKEN_HEADER } from "./settings_path.ts";
import { serverManifest } from "./plugins/fixtures.ts";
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

/** Where an engine listens: a port or a socket file. */
type Place = number | string;
interface Forwarder { port: number; target: Place; seen: string }
/** A TCP forwarder that knows nothing of HTTP. `seen` is every byte clients sent through it. */
async function forwarder(): Promise<Forwarder> {
  const f: Forwarder = { port: 0, target: 0, seen: "" };
  const open = new Set<Socket>();
  const srv = createServer((client) => {
    const engine = typeof f.target === "string" ? connect(f.target) : connect(f.target, "127.0.0.1");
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

/** Where the engine of `h` publishes its token file and nonce record. */
const published = (h: Home): string => discoveryDir(h.env, h.home);
const holderFiles = (h: Home): string => join(h.data, "lane-holders");

interface Home { root: string; data: string; home: string; ws: string; env: Record<string, string> }
/** Code that leaves the name, arguments and environment of a started child in a file of its own. */
const record = (root: string): string => `require("node:fs").writeFileSync(${JSON.stringify(join(root, "child-"))} + process.pid + ".json", JSON.stringify({ program: require("node:path").basename(process.argv[1]), argv: process.argv.slice(2), env: process.env }));`;
interface Child { program: string; argv: string[]; env: Record<string, string> }
function children(h: Home): Child[] {
  return readdirSync(h.root).filter((f) => f.startsWith("child-")).flatMap((f) => { try { return [JSON.parse(readFileSync(join(h.root, f), "utf8")) as Child]; } catch { return []; } /* still being written */ });
}
function newHome(settingsExtra: Record<string, unknown> = {}): Home {
  const root = mkdtempSync(join(tmpdir(), "lucid-public-port-"));
  cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
  const [data, home, ws] = ["data", "home", "ws"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string];
  const settings = join(data, "gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: ws, ...settingsExtra }));
  const omp = buildFakeOmp(join(root, "shim"), REPO, record(root));
  // A stand-in for bwrap, so the fake omp can read this checkout and bun.
  const bin = join(root, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  Object.assign(env, isolatedHome(home), {
    LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0",
    // As the app starts it, and as LUCID Creator: every address the engine can hand to an agent is there.
    LUCID_BUILD_FLAVOR: "creator", LUCID_MAIN_PID: String(process.pid),
    // Without a built holder any file will do: the engine then writes the lane endpoint file, and no test without one
    // starts a lane.
    LUCID_HOLDER_BIN: HOLDER ?? join(bin, "bwrap"),
  });
  const path = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  env[path] = [bin, dirname(process.execPath), env[path]].join(delimiter);
  return { root, data, home, ws, env };
}

const token = (): string => randomBytes(32).toString("hex");
/** Start the engine with this start line, or without one. */
const spawnEngine = (env: Record<string, string>, line: EngineHandoff | null) => Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
  cwd: REPO, env: line ? { ...env, [HANDOFF_ENV]: "stdin" } : env, stdin: line ? Buffer.from(handoffLine(line)) : "ignore", stdout: "pipe", stderr: "pipe",
});
interface Engine { proc: ReturnType<typeof spawnEngine>; bound: Place; given: number; token: string; err: () => string }
let sockets = 0;
/** Start an engine and wait until it is up: behind a public port on a new socket file or, `on` "port", on a port the OS
 *  picks. Without a public port it starts without a line. */
async function boot(h: Home, publicPort: number | null, on: "socket" | "port" = "socket", more: Partial<EngineHandoff> = {}): Promise<Engine> {
  const socket = publicPort !== null && on === "socket" ? join(h.root, `${++sockets}.sock`) : null;
  const env = { ...h.env, PORT: "0" };
  const line = publicPort === null ? null : { mainToken: token(), publicPort, ...(socket ? { engineSocket: socket } : {}), ...more };
  const proc = spawnEngine(line ? env : { ...env, LUCID_MAIN_TOKEN: token() }, line);
  cleanup.push(async () => { proc.kill("SIGKILL"); await proc.exited; });
  let out = "";
  let err = "";
  const drain = async (s: ReadableStream<Uint8Array>, add: (t: string) => void): Promise<void> => { const d = new TextDecoder(); for await (const c of s) add(d.decode(c, { stream: true })); };
  void drain(proc.stdout, (t) => { out += t; });
  void drain(proc.stderr, (t) => { err += t; });
  const up = publicPort === null || socket ? /→ http:\/\/localhost:(\d+)\n/ : /listening on private port (\d+), given out as \d+\n/;
  const port = await until("the engine", () => { if (proc.exitCode !== null) throw new Error(`the engine exited: ${err}`); return Number(up.exec(out)?.[1]); }, BOOT_MS);
  const bound = socket ?? port;
  const given = publicPort ?? port;
  if (publicPort !== null) expect(out).toContain(`→ http://localhost:${given}\n`);
  const found = readDiscovery(discoveryPath(published(h), given))?.token;
  if (!found) throw new Error(`no discovery file for port ${given}`);
  if (line) expect(found).toBe(line.mainToken);
  return { proc, bound, given, token: found, err: () => err };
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
  const hit = children(h).find((r) => r.env.LUCID_INTERJECT_TARGET);
  if (!hit) throw new Error("no agent was started");
  return hit.env;
}

/** Every file the engine left, as path and text. A lock file without access rights is left out: it is empty and stays
 *  shut while its holder runs (common_lock.ts). */
function files(dir: string): { path: string; text: string }[] {
  return readdirSync(dir, { recursive: true, encoding: "utf8" }).map((f) => join(dir, f))
    .filter((p) => { try { const s = statSync(p); return s.isFile() && !(p.endsWith(".lock") && process.platform !== "win32" && (s.mode & 0o777) === 0); } catch { return false; } })
    .map((path) => ({ path, text: readFileSync(path, "latin1") }));
}

/** The loopback addresses in `text`, as ports. */
const loopbackPorts = (text: string): number[] => [...text.matchAll(/(?:127\.0\.0\.1|localhost):(\d+)/g)].map((m) => Number(m[1]));

/** What an engine given out as `port` hands to its agent and writes to disk. */
function expectEverythingNames(h: Home, port: number): void {
  const env = agentEnv(h);
  const urls = Object.entries(env).filter(([k, v]) => k.startsWith("LUCID_") && v.startsWith("http://127.0.0.1:"));
  expect(urls.length).toBe(34); // 32 on staging plus LUCID_WEB_READ_URL (P-EGRESS.3) and LUCID_TOOL_APPROVAL_URL (P-AUTO.FULL2), from master
  expect(urls.filter(([, v]) => new URL(v).port !== String(port))).toEqual([]);
  expect(env.LUCID_DEV_URL).toBe(`http://127.0.0.1:${port}`);
  expect(env.LUCID_SECRET_REQUEST_URL).toBe(`http://127.0.0.1:${port}/api/secret/request`);
  expect(readDiscovery(discoveryPath(published(h), port))?.port).toBe(port);
  expect(readNonceRecord(noncePath(published(h), port))?.port).toBe(port);
  expect(readEnginePort(join(holderFiles(h), "engine-endpoint.json"))).toBe(port);
  const manifests = files(h.data).filter((f) => f.text.includes('"controlPlane"'));
  expect(manifests.map((f) => JSON.parse(f.text).controlPlane.port)).toEqual([port]);
}

const status = (port: number, headers: Record<string, string>, method = "GET"): Promise<number> => new Promise((resolve, reject) => {
  const req = request({ host: "127.0.0.1", port, path: "/api/health", method, headers }, (res) => { res.resume(); res.on("end", () => resolve(res.statusCode!)); });
  req.on("error", reject);
  req.end(method === "POST" ? "{}" : undefined);
});

describe("an engine behind a public port", () => {
  test.each(["socket", "port"] as const)("a chat and its agent's call back go through it, and nothing given out names the engine's own %s", async (on) => {
    const h = newHome();
    const f = await forwarder();
    const e = await boot(h, f.port, on);
    f.target = e.bound;
    expect(e.bound).not.toBe(f.port);
    const names = (text: string): boolean => (typeof e.bound === "string" ? text.includes(e.bound) : loopbackPorts(text).includes(e.bound) || new RegExp(`"port":\\s*${e.bound}\\b`).test(text));

    expect(await chat(e, "[drain] hello")).toContain("(engine callback: 200)");
    expect(f.seen).toContain("GET /api/interject/pending?");
    expectEverythingNames(h, f.port);
    expect(agentEnv(h).PORT).toBe(String(f.port));
    expect(Object.values(agentEnv(h)).filter((v) => names(v) || v === e.token)).toEqual([]);
    expect(agentEnv(h)[HANDOFF_ENV]).toBeUndefined();
    expect(existsSync(join(h.home, ".omp", `lucid-last-session-${f.port}.json`))).toBe(true);
    const build = await api(e, "/api/build-info");
    expect(build.port).toBe(f.port);
    expect(build.portRolledFrom ?? null).toBeNull();

    const left = [...files(h.data), ...files(h.home)];
    expect(left.filter((x) => x.path.includes(`-${e.bound}.`) || names(x.text)).map((x) => x.path)).toEqual([]);
  }, 120_000);

  test("Host and Origin are checked against the public port, also on the private one", async () => {
    const f = await forwarder();
    const e = await boot(newHome(), f.port, "port");
    f.target = e.bound;
    const pub = `127.0.0.1:${f.port}`;
    const priv = `127.0.0.1:${e.bound}`;
    const json = { "content-type": "application/json" };
    for (const port of [f.port, Number(e.bound)]) {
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

  test.skipIf(!HOLDER)("a held lane comes back after a restart on another socket file, and its signed calls still arrive", async () => {
    const h = newHome();
    const f = await forwarder();
    const holders = holderFiles(h);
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

/** A home with the headroom setting on and a fake `headroom` that records how each start of it was called. */
function headroomHome(): Home {
  const h = newHome({ headroomEnabled: true });
  const bin = join(h.home, ".local", "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "headroom"), `#!${process.execPath}\n${record(h.root)}\nconsole.log("fake-headroom 0.0.0");\n`, { mode: 0o755 });
  return h;
}

const headroom = (c: Child): boolean => c.program === "headroom";
const proxy = (c: Child): boolean => headroom(c) && c.argv[0] === "proxy";
const version = (c: Child): boolean => !headroom(c) && c.argv[0] === "--version";
const signIn = (c: Child): boolean => c.argv.includes("auth-broker");
const agent = (c: Child): boolean => !!c.env.LUCID_INTERJECT_TARGET;

/** Start an engine that has headroom on, chat once and start a sign-in; the children recorded on the way. */
async function everyChild(): Promise<{ port: number; seen: Child[] }> {
  const h = headroomHome();
  const f = await forwarder();
  const e = await boot(h, f.port);
  f.target = e.bound;
  await chat(e, "hello");
  expect((await api(e, "/api/auth/oauth", { oauthId: "anthropic" })).started).toBe(true);
  await until("the headroom proxy", () => children(h).some(proxy));
  return { port: f.port, seen: children(h) };
}

// A script stands in for headroom here, which Windows cannot start under the name headroom.exe.
describe.skipIf(process.platform === "win32")("the children of an engine behind a public port", () => {
  const expectPublic = (port: number, list: Child[]): void => {
    const of = (c: Child) => ({ program: c.program, argv: c.argv, PORT: c.env.PORT, announced: c.env[HANDOFF_ENV] });
    expect(list.map(of)).toEqual(list.map((c) => ({ ...of(c), PORT: String(port), announced: undefined })));
  };

  test("headroom, started with the engine, and the agent get the public port as PORT, and no start line is announced to them", async () => {
    const { port, seen } = await everyChild();
    for (const kind of [headroom, proxy, agent]) expect(seen.some(kind)).toBe(true);
    expectPublic(port, seen.filter((c) => headroom(c) || agent(c)));
  }, 120_000);

  test.skip("every recorded child gets the public port as PORT, and no start line is announced to them (waits for the shared spawn change)", async () => {
    const { port, seen } = await everyChild();
    for (const kind of [headroom, proxy, version, signIn, agent]) expect(seen.some(kind)).toBe(true);
    expectPublic(port, seen);
  }, 120_000);
});

describe("two engines given out as one port", () => {
  // Windows ends a process without its exit handlers, so there is nothing to observe there.
  test.skipIf(process.platform === "win32")("the one that exits leaves the other one's discovery and nonce files", async () => {
    const h = newHome();
    const f = await forwarder();
    const first = await boot(h, f.port);
    const second = await boot(h, f.port);
    const found = discoveryPath(published(h), f.port);
    const nonce = noncePath(published(h), f.port);
    await until("the second engine's files", () => readDiscovery(found)?.pid === second.proc.pid && readNonceRecord(nonce)?.pid === second.proc.pid);

    first.proc.kill("SIGTERM");
    await first.proc.exited;
    expect(readDiscovery(found)?.pid).toBe(second.proc.pid);
    expect(readNonceRecord(nonce)?.pid).toBe(second.proc.pid);

    second.proc.kill("SIGTERM");
    await second.proc.exited;
    expect([existsSync(found), existsSync(nonce)]).toEqual([false, false]);
  }, 180_000);
});

test("an engine whose watched parent did not start it uses the public port for the last session, and names its own port when the parent goes", async () => {
  const h = newHome();
  const parent = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 1000)"], { stdin: "ignore", stdout: "ignore", stderr: "ignore" });
  cleanup.push(() => parent.kill("SIGKILL"));
  h.env.LUCID_MAIN_PID = String(parent.pid);
  const f = await forwarder();
  const e = await boot(h, f.port);
  f.target = e.bound;
  await chat(e, "hello");
  expect(readdirSync(join(h.home, ".omp")).filter((n) => n.startsWith("lucid-last-session-"))).toEqual([`lucid-last-session-${f.port}.json`]);
  parent.kill("SIGKILL");
  await e.proc.exited;
  await until("the engine's last words", () => e.err().includes("is gone"));
  expect(e.err()).toContain(`exiting so ${e.bound} and`);
}, 120_000);

test("with its own port taken the engine exits and names the variable that moves it", async () => {
  const h = newHome();
  const taken = createServer();
  await new Promise<void>((done) => taken.listen(0, "127.0.0.1", done));
  cleanup.push(() => { taken.close(); });
  const own = (taken.address() as AddressInfo).port;
  const f = await forwarder();
  const proc = spawnEngine({ ...h.env, PORT: String(own) }, { mainToken: token(), publicPort: f.port });
  cleanup.push(() => proc.kill("SIGKILL"));
  const err = await new Response(proc.stderr).text();
  expect(await proc.exited).toBe(48);
  expect(err).toContain(`port ${own} is already in use`);
  expect(err).toContain("set PORT, the engine's own port,");
  expect(err).not.toContain("LUCID_PORT");
}, 120_000);

test("the Remote Agents panel is opened for the public port", async () => {
  const h = newHome();
  // A stand-in for the plugin, installed by hand: it answers its health check and notes the origin it is asked for.
  const root = join(h.data, "plugins", "remote-spokes");
  const app = join(root, "0.1.0", "app");
  mkdirSync(app, { recursive: true });
  const seen = join(h.root, "panel.json");
  const server = `const fs = require("fs");
require("http").createServer((req, res) => {
  let body = "";
  req.on("data", (d) => { body += d; });
  req.on("end", () => {
    if (req.url === "/host/panel/bootstrap") fs.writeFileSync(${JSON.stringify(seen)}, body);
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ secret: "a".repeat(64) }));
  });
}).listen(Number(process.env.PORT), process.env.HOST);
`;
  const payload = { "LICENSE": "test fixture\n", "app/server.cjs": server, "app/mcp.cjs": "process.stdin.resume();\n" };
  for (const [rel, body] of Object.entries(payload)) writeFileSync(join(root, "0.1.0", rel), body);
  const listed = Object.fromEntries(Object.entries(payload).map(([rel, body]) => [rel, createHash("sha256").update(body).digest("hex")]));
  writeFileSync(join(root, "0.1.0", "lucid-plugin.json"), JSON.stringify(serverManifest({ id: "remote-spokes", files: listed })));
  writeFileSync(join(root, "current.json"), JSON.stringify({ id: "remote-spokes", version: "0.1.0", installedAt: "2026-01-01T00:00:00.000Z", signed: false }));
  h.env.LUCID_ELECTRON_EXE = process.execPath;
  const f = await forwarder();
  const e = await boot(h, f.port);
  f.target = e.bound;
  // The engine is killed at the end without its exit handlers, so the plugin is stopped through it first.
  cleanup.push(() => api(e, "/api/plugins/stop", { id: "remote-spokes" }).then(() => {}, () => {}));
  const opened = await api(e, "/api/plugins/start", { id: "remote-spokes" });
  expect(opened.url).toContain("#bootstrap=");
  expect(JSON.parse(readFileSync(seen, "utf8"))).toEqual({ origin: `http://127.0.0.1:${f.port}` });
}, 120_000);

test("the engine proves itself with the secret of its start line, and one without a secret answers as ever", async () => {
  const secret = token();
  const challenge = token();
  const health = async (port: number, headers: Record<string, string>): Promise<unknown> => (await fetch(`http://127.0.0.1:${port}/api/health`, { headers })).json();
  const front = await forwarder();
  const e = await boot(newHome(), front.port, "socket", { engineSecret: secret });
  front.target = e.bound;
  const { nonce } = await health(front.port, {}) as { nonce: string };
  expect(await health(front.port, {})).toEqual({ ok: true, nonce });
  expect(await health(front.port, { [CHALLENGE_HEADER]: challenge })).toEqual({ ok: true, nonce, proof: engineProof(secret, challenge) });
  expect(await health(front.port, { [CHALLENGE_HEADER]: "x" })).toEqual({ ok: true, nonce });
  const alone = await boot(newHome(), null);
  expect(Object.keys(await health(alone.given, { [CHALLENGE_HEADER]: challenge }) as object)).toEqual(["ok", "nonce"]);
}, 2 * BOOT_MS);

test("without a public port the engine gives out the port it is bound to", async () => {
  const h = newHome();
  const e = await boot(h, null);
  expect(await chat(e, "[drain] hello")).toContain("(engine callback: 200)");
  expectEverythingNames(h, e.given);
  expect(agentEnv(h).PORT).toBe("0");
  expect(await status(e.given, { host: `127.0.0.1:${e.given}` })).toBe(200);
}, 120_000);

/** The status of a settings change sent to the engine with this token. */
const change = (e: Engine, internal: string): Promise<number> => fetch(`http://127.0.0.1:${e.given}${SETTINGS_CHANGE_ROUTE}`, { method: "POST", headers: { [SETTINGS_TOKEN_HEADER]: internal, "content-type": "application/json" }, body: "{}" }).then((r) => r.status);

test("the owner of the settings takes its token from the start line, not from the environment", async () => {
  const h = newHome();
  const [named, handed] = [token(), token()];
  Object.assign(h.env, { LUCID_SETTINGS_ROLE: "owner", LUCID_SETTINGS_TOKEN: named });
  const f = await forwarder();
  const e = await boot(h, f.port, "socket", { settingsToken: handed });
  f.target = e.bound;
  const [right, wrong] = [await change(e, handed), await change(e, named)];
  expect(wrong).toBe(403);
  expect(right).not.toBe(403); // the empty message itself is refused
  expect((await api(e, "/api/settings", undefined)).ok).not.toBe(false);
}, 120_000);

describe("an engine that does not start", () => {
  const ends = async (proc: ReturnType<typeof spawnEngine>): Promise<string> => {
    cleanup.push(() => proc.kill("SIGKILL"));
    const err = await new Response(proc.stderr).text();
    expect(await proc.exited).toBe(1);
    return err;
  };

  test("says that the announced line did not come", async () => {
    const h = newHome();
    expect(await ends(spawnEngine({ ...h.env, PORT: "0", [HANDOFF_ENV]: "stdin" }, null))).toContain("[engine] error: not started: the program that started it announced a line on standard input and none came");
  }, 120_000);

  test("says that the settings token is missing from the line", async () => {
    const h = newHome();
    const mine = token();
    const err = await ends(spawnEngine({ ...h.env, PORT: "0", LUCID_SETTINGS_ROLE: "owner", LUCID_SETTINGS_TOKEN: token() }, { mainToken: mine }));
    expect(err).toContain("LUCID_SETTINGS_TOKEN is missing");
    expect(err).not.toContain(mine);
  }, 120_000);

  test("names a socket file that it cannot listen on", async () => {
    const h = newHome();
    const socket = join(h.root, "no-such-folder", "e.sock");
    expect(await ends(spawnEngine({ ...h.env, PORT: "0" }, { mainToken: token(), publicPort: 5319, engineSocket: socket }))).toContain(socket);
  }, 120_000);
});
