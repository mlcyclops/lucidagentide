// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The front door before the REAL engine (desktop/dev.ts), which it starts itself, with the house fake ACP agent as
// omp. Home, data root and workspace are temporary folders. Run by hand, since it needs `bun install` in the root and
// in desktop/, with the version of bun that the app ships:
//
//   cargo build -p lucid-engine            (in native/)
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_engine.ts BINARY'
//
// BINARY is the path to lucid-engine-rs. It opens thousands of connections, so it runs in a network of its own.
//
// "Direct" below is the same request on the engine's socket file, so the engine has the chat here (real_chat.ts: the
// front door's own). LUCID_HOLDER_BIN adds the held lane.

import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect, createServer, type AddressInfo, type NetConnectOpts } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { handoffLine } from "../../../../desktop/engine_handoff.ts";
import { buildFakeOmp, isolatedHome } from "../../../../desktop/scripts/demo_fake_omp.ts";
import { withoutSandbox } from "./real_common.ts";

const REPO = join(import.meta.dir, "..", "..", "..", "..");
const BINARY = process.argv[2];
if (!BINARY) throw new Error("usage: bun real_engine.ts <lucid-engine-rs>");
const UI = "ui".padEnd(64, "0");
const SETTINGS = "st".padEnd(64, "0");

function check(what: string, ok: unknown, detail: unknown = ""): void {
  if (!ok) throw new Error(`FAIL: ${what} ${typeof detail === "string" ? detail : JSON.stringify(detail)}`);
  console.log(`  ok  ${what}`);
}
async function until<T>(what: string, probe: () => T | Promise<T>, ms = 60_000): Promise<NonNullable<T>> {
  for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(25)) {
    const v = await probe();
    if (v) return v;
  }
  throw new Error(`timed out waiting for ${what}`);
}

/** The front door's port, or an engine's socket file. */
type Place = number | string;
const reach = (place: Place): NetConnectOpts => (typeof place === "string" ? { path: place } : { port: place, host: "127.0.0.1" });
let connections = 0;
/** One request on a connection of its own, byte for byte: the reply without the date. */
function raw(place: Place, request: string): Promise<string> {
  if (++connections > 6_000) throw new Error("more than 6000 connections");
  return new Promise((resolve, reject) => {
    const s = connect(reach(place), () => s.write(request, "latin1"));
    let got = "";
    s.on("data", (d) => { got += d.toString("latin1"); });
    s.on("error", reject);
    s.on("close", () => resolve(got.replace(/^date: .*\r\n/im, "").replace(/^connection: close\r\n/im, "")));
  });
}
const open = (place: Place): Promise<boolean> => new Promise((resolve) => {
  const s = connect(reach(place), () => { s.destroy(); resolve(true); });
  s.on("error", () => resolve(false));
});

const root = mkdtempSync(join(tmpdir(), "lucid-front-door-"));
const [data, home, ws, bin] = ["data", "home", "ws", "bin"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string, string];
const settings = join(data, "gui.json");
writeFileSync(settings, JSON.stringify({ workspace: ws }));
const omp = buildFakeOmp(join(root, "shim"), REPO, `require("node:fs").writeFileSync(${JSON.stringify(join(root, "child-"))} + process.pid + ".json", JSON.stringify(process.env));`);
const env: Record<string, string> = {};
for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
Object.assign(env, isolatedHome(home), {
  LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0",
  LUCID_ENGINE_HANDOFF: "stdin", PATH: [bin, dirname(process.execPath), withoutSandbox(env.PATH ?? "", join(root, "links"))].join(delimiter),
  // Without LUCID_HOLDER_BIN no lane is held, also where a holder is built and the engine would find it.
  ...(process.env.LUCID_HOLDER_BIN ? { LUCID_HOLDER_BIN: process.env.LUCID_HOLDER_BIN } : { LUCID_LANE_HOLDERS: "0" }),
});

async function freePort(): Promise<number> {
  const probe = createServer();
  await new Promise<void>((done) => probe.listen(0, "127.0.0.1", done));
  const port = (probe.address() as AddressInfo).port;
  await new Promise((done) => probe.close(done));
  return port;
}
const pub = await freePort();

let out = "";
let err = "";
/** A front door, started from another folder than the engine's. */
const owners = join(root, "owners.json");
writeFileSync(owners, JSON.stringify({ chat: "typescript" }));
const start = (port = pub) => Bun.spawn([BINARY, "--port", String(port), "--owners", owners, "--engine-folder", REPO, "--", process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: root, env, stdin: Buffer.from(handoffLine({ mainToken: UI, settingsToken: SETTINGS })), stdout: "pipe", stderr: "pipe" });
let door = start();
const drain = async (s: ReadableStream<Uint8Array>, add: (t: string) => void): Promise<void> => { const d = new TextDecoder(); for await (const c of s) add(d.decode(c, { stream: true })); };
const listen = (): void => { void drain(door.stdout, (t) => { out += t; }); void drain(door.stderr, (t) => { err += t; }); };
listen();
/** The socket file of the engine that started last, from the front door's note in the data folder. */
const socketFile = (): string => { try { return JSON.parse(readFileSync(join(data, `lucid-front-door-${pub}.json`), "utf8")).socket; } catch { return ""; } };

const base = `http://127.0.0.1:${pub}`;
const json = { "x-lucid-token": UI, "content-type": "application/json" };
const post = (path: string, body: unknown, signal?: AbortSignal): Promise<Response> => fetch(base + path, { method: "POST", headers: json, body: JSON.stringify(body), signal });
const api = async (path: string, body?: unknown): Promise<any> => {
  const res = body === undefined ? await fetch(base + path, { headers: json }) : await post(path, body);
  const parsed = await res.json() as { data?: unknown };
  return parsed.data ?? parsed;
};
const chat = async (text: string): Promise<string> => (await post("/api/chat", { text })).text();
const message = (method: string, target: string, headers: string): string => `${method} ${target} HTTP/1.1\r\nHost: 127.0.0.1:${pub}\r\nConnection: close\r\n${headers}${method === "POST" ? "Content-Type: application/json\r\nContent-Length: 2\r\n\r\n{}" : "\r\n"}`;

let holder = 0;
try {
  const first = await until("the engine", async () => (await fetch(base + "/api/health").catch(() => null))?.ok ? socketFile() : "");
  console.log(`engine on ${first}, front door on ${pub}`);

  console.log("\nfiles and the guard");
  for (const path of ["/", "/app.js", "/styles.css", "/no/such/file", "/design_worker.js"]) {
    const [a, b] = await Promise.all([fetch(base + path), fetch(base + path, { unix: first })]);
    const [x, y] = [Buffer.from(await a.arrayBuffer()), Buffer.from(await b.arrayBuffer())];
    check(`${path}: ${a.status}, ${x.length} bytes`, a.status === b.status && x.equals(y) && a.headers.get("content-type") === b.headers.get("content-type"));
  }
  for (const [what, request] of [
    ["another Host", "GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n"],
    ["a foreign Origin", message("POST", "/api/health", "Origin: http://evil.example\r\n")],
    ["a body that is not JSON", `POST /api/health HTTP/1.1\r\nHost: 127.0.0.1:${pub}\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: 1\r\n\r\nx`],
  ] as const) {
    const [a, b] = [await raw(pub, request), await raw(first, request)];
    check(`${what}: 403, the same as direct`, a.startsWith("HTTP/1.1 403 ") && a.toLowerCase() === b.toLowerCase(), [a, b]);
  }

  console.log("\nchat, and the agent's call back");
  check("the agent's call back arrives (agent token)", (await chat("[drain] hello")).includes("(engine callback: 200)"));
  const agentEnv = readdirSync(root).filter((f) => f.startsWith("child-")).map((f) => JSON.parse(readFileSync(join(root, f), "utf8")) as Record<string, string>).find((e) => e.LUCID_INTERJECT_URL)!;
  const agent = new URL(agentEnv.LUCID_INTERJECT_URL!);
  check("the agent was given the public port", agent.port === String(pub));
  const AGENT = agent.searchParams.get("t")!;

  console.log("\nwho wrote a line");
  // The engine writes a folder that an agent names to its standard error (a refused grant).
  const planted = "[front-door] the TypeScript engine z";
  await fetch(`${base}/api/sandbox/grant?t=${AGENT}`, { method: "POST", headers: { "x-lucid-token": AGENT, "content-type": "application/json" }, body: JSON.stringify({ path: `/x\n${planted}`, mode: "read" }) });
  await until("the engine's line about it", () => out.includes(planted), 10_000);
  check("it is on the front door's standard output, and the standard error holds the front door's own lines only", !err.includes(planted) && err.split("\n").every((l) => !l || l.startsWith("[front-door] ")), err.slice(-600));

  console.log("\ntokens on every route");
  const dev = readFileSync(join(REPO, "desktop", "dev.ts"), "utf8");
  const routes = new Set<string>();
  for (const f of new Bun.Glob("**/*.ts").scanSync(join(REPO, "desktop"))) {
    if (/node_modules|^renderer|^scripts|^build|\.test\.ts$/.test(f)) continue;
    for (const m of readFileSync(join(REPO, "desktop", f), "utf8").matchAll(/"(\/api\/[\w./-]+)"/g)) routes.add(m[1]!);
  }
  const block = dev.slice(dev.indexOf("const QUERY_TOKEN_ROUTES"));
  const agentRoutes = new Set([...block.slice(0, block.indexOf("]);")).matchAll(/"(\/api\/[^"]+)"/g)].map((m) => m[1]!));
  const pair = await api("/api/controller/pair", { name: "c1", workspace: ws });
  const controller = String(pair.token);
  check("a controller is paired", controller.length > 20);
  // Refusals run no handler, so every route can be asked.
  let asked = 0;
  const same = async (request: string, status: number | null): Promise<void> => {
    const [a, b] = await Promise.all([raw(pub, request), raw(first, request)]);
    if (a.toLowerCase() !== b.toLowerCase() || (status !== null && !a.startsWith(`HTTP/1.1 ${status} `))) throw new Error(`FAIL: ${request}\n${a.slice(0, 400)}\n---\n${b.slice(0, 400)}`);
    asked++;
  };
  // Two routes are not part of this comparison.
  const guarded = [...routes].filter((r) => r !== "/api/health" && r !== "/api/secret/request" && !r.endsWith("/"));
  for (const [n, r] of guarded.entries()) {
    const kinds = [message("GET", r, ""), message("POST", r, `x-lucid-token: ${"0".repeat(64)}\r\n`)];
    if (!agentRoutes.has(r)) kinds.push(message(n % 2 ? "GET" : "POST", `${r}?t=${AGENT}`, `x-lucid-token: ${AGENT}\r\n`));
    if (!r.startsWith("/api/controller/")) kinds.push(message(n % 2 ? "POST" : "GET", r, `x-lucid-token: ${controller}\r\n`));
    for (const request of kinds) await same(request, 403);
  }
  check(`${asked} refused requests on ${guarded.length} routes answer as direct`, guarded.length > 500, guarded.length);
  // Accepted tokens: a method that a route does not take passes the token check and then runs no handler.
  asked = 0;
  const byMethod = [...new Set([...dev.matchAll(/p === "(\/api\/[\w./-]+)" && req\.method === "/g)].map((m) => m[1]!))].filter((r) => dev.split(`"${r}"`).length === 2);
  for (const r of byMethod) await same(message("OPTIONS", r, `x-lucid-token: ${UI}\r\n`), 404);
  for (const r of agentRoutes) if (byMethod.includes(r)) await same(message("OPTIONS", `${r}?t=${AGENT}`, ""), 404);
  await same(message("GET", "/api/controller/lanes", `x-lucid-token: ${controller}\r\n`), 200);
  await same(message("GET", `/api/interject/pending?target=master&t=${AGENT}`, ""), 200);
  await same(message("GET", "/api/chat/status", `x-lucid-token: ${UI}\r\n`), 200);
  check(`${asked} accepted requests answer as direct`, asked > 50, asked);

  const handshake = message("GET", "/", "").replace("Connection: close", "Connection: Upgrade, close\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==");
  const [viaDoor, direct] = [await raw(pub, handshake), await raw(first, handshake)];
  check("a web socket is answered as direct: the engine has none", viaDoor.startsWith("HTTP/1.1 200 ") && viaDoor.toLowerCase() === direct.toLowerCase(), [viaDoor.slice(0, 300), direct.slice(0, 300)]);
  const internal = (place: Place, path: string, token: string): Promise<string> => raw(place, message("POST", path, `x-lucid-internal: ${token}\r\n`));
  // The front door owns the settings: the engine behind it sends its changes to the public port, with a token of their own (the message here is none), and takes none itself.
  const change = "/internal/settings/change";
  check("a settings change is taken by the front door, with its own token only", (await internal(pub, change, SETTINGS)).startsWith("HTTP/1.1 400 ") && (await internal(pub, change, UI)).startsWith("HTTP/1.1 403 ") && (await internal(first, change, SETTINGS)).startsWith("HTTP/1.1 404 "));
  const event = "/internal/security/event";
  check("the engine's own internal route: refused by the front door with any token, and on its socket with another one", (await internal(pub, event, SETTINGS)).startsWith("HTTP/1.1 403 ") && (await internal(pub, event, UI)).startsWith("HTTP/1.1 403 ") && (await internal(first, event, UI)).startsWith("HTTP/1.1 403 "));

  console.log("\nuploads");
  const file = Buffer.alloc(3_900_000, "0123456789abcdef\n");
  const attached = await fetch(`${base}/api/attachments`, { method: "POST", headers: json, body: JSON.stringify({ name: "big.txt", dataBase64: file.toString("base64") }) });
  const stored = JSON.stringify(await attached.json());
  check(`a file of ${file.length} bytes is attached: ${stored.slice(0, 120)}`, attached.status === 200 && stored.includes('"ok":true'), stored);
  // Longer than the 60 s after which the engine closes a silent connection on a port.
  const pausedAt = Date.now();
  const paused = await new Promise<string>((resolve, reject) => {
    const s = connect(reach(pub), () => s.write(`${message("POST", "/api/attachments/describe", `x-lucid-token: ${UI}\r\n`).slice(0, -1)}`));
    setTimeout(() => s.write("}"), 66_000);
    let got = "";
    s.on("data", (d) => { got += d.toString("latin1"); });
    s.on("error", reject);
    s.on("close", () => resolve(got));
  });
  check(`an upload that pauses for ${Date.now() - pausedAt} ms arrives`, paused.startsWith("HTTP/1.1 200 "), paused.slice(0, 300));

  console.log("\nstreams");
  const slow = await post("/api/chat", { text: "[slow 65s] wait" });
  const reader = slow.body!.getReader();
  const at: number[] = [];
  let text = "";
  const begun = Date.now();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    at.push(Date.now() - begun);
    text += Buffer.from(value).toString();
  }
  // The engine reports progress every few seconds while the model is silent.
  const quiet = at.map((t, n) => t - (at[n - 1] ?? 0));
  check(`a 65 s turn stays open and arrives in ${at.length} pieces, never more than ${Math.max(...quiet)} ms apart`, at.length > 10 && Math.max(...quiet) < 16_000 && text.includes('"done"') && Date.now() - begun > 60_000, text.slice(0, 500));

  // A client that leaves a turn: the turn goes on, and a second client can listen to it.
  const gone = new AbortController();
  const left = await post("/api/chat", { text: "[slow 4s] still here" }, gone.signal);
  await left.body!.getReader().read();
  gone.abort();
  check("a turn goes on when its client leaves", (await api("/api/chat/status")).running === true);
  check("and another client can listen to its end", (await (await post("/api/chat/attach", {})).text()).includes("still here"));

  if (process.env.LUCID_HOLDER_BIN) {
    console.log("\na held lane across an engine restart");
    const holders = join(data, "lane-holders");
    const record = (): { pid: number } | null => { try { const n = readdirSync(holders).find((x) => x.endsWith(".lane.json")); return n ? JSON.parse(readFileSync(join(holders, n), "utf8")) : null; } catch { return null; } };
    const id = String((await api("/api/fleet/spawn", { cwd: ws, name: "held" })).lane.id);
    holder = (await until("the holder", record)).pid;
    const ask = async (text: string): Promise<string> => {
      await until("the lane", async () => ["awaiting-input", "done"].includes((await api("/api/fleet/status")).lanes?.find((l: { id: string }) => l.id === id)?.status));
      const replies = async (): Promise<string[]> => ((await api(`/api/fleet/transcript?laneId=${id}`)).turns ?? []).filter((t: { role: string }) => t.role === "assistant").map((t: { text: string }) => t.text);
      const before = (await replies()).length;
      await (await post("/api/fleet/prompt", { laneId: id, text })).text();
      return until("the reply", async () => { const now = await replies(); return now.length > before ? now.at(-1) : null; });
    };
    check("its signed call back holds", (await ask("[drain] one")).includes("(engine callback: 200)"));
    const engine = Number(Bun.spawnSync(["pgrep", "-P", String(door.pid), "-f", "dev.ts"]).stdout.toString().trim());
    process.kill(engine, "SIGKILL"); // our own engine, found as the child of our own front door
    // Right after the end it is only known that the engine has ended, and a moment later why.
    const down = await until("the error", async () => { const t = await (await fetch(base + "/api/health")).text(); return t.includes("it ended with") ? t : null; });
    check(`meanwhile: ${down}`, down.includes('"code":"engine_down"'));
    await until("the next engine", async () => (await fetch(base + "/api/health")).ok);
    check("the next engine has another socket file", socketFile() !== first);
    check("its signed call back holds after the restart", (await ask("[drain] two")).includes("(engine callback: 200)"));
    await api("/api/fleet/remove", { laneId: id, force: true });
    // No holders from here on. A lane that one keeps running is not taken back by the second LUCID below, which runs
    // without holders and starts no second agent on its session.
    env.LUCID_LANE_HOLDERS = "0";
    door.kill("SIGTERM");
    await door.exited;
    door = start();
    listen();
    await until("the engine without holders", async () => (await fetch(base + "/api/health").catch(() => null))?.ok);
  }

  console.log("\na second LUCID on the same data folder");
  const asks = (port: number, token: string, path: string, body?: unknown): Promise<Response> =>
    fetch(`http://127.0.0.1:${port}${path}`, { method: body === undefined ? "GET" : "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });
  const pairings = (): string[] => (JSON.parse(readFileSync(join(data, "controller-pairings.json"), "utf8")) as { pairings: { name: string }[] }).pairings.map((p) => p.name);
  // The first one has a controller lane, and a pairing that the second one finds at its start.
  const c2 = String((await api("/api/controller/pair", { name: "c2", workspace: ws })).token);
  const spawned = await (await asks(pub, c2, "/api/controller/spawn", {})).json() as { data?: { lane?: { id?: string } }; error?: string };
  const lane = spawned.data?.lane?.id ?? "";
  check("the first one runs a controller lane", lane, spawned);
  const lanesOf = async (port: number): Promise<string[]> => (((await (await asks(port, UI, "/api/fleet/status")).json()) as { data: { lanes?: { id: string }[] } }).data.lanes ?? []).map((l) => l.id);
  const pub2 = await freePort();
  const door2 = start(pub2);
  void drain(door2.stdout, () => {});
  void drain(door2.stderr, () => {});
  try {
    await until("the second engine", async () => (await fetch(`http://127.0.0.1:${pub2}/api/health`).catch(() => null))?.ok);
    // A controller route answers once the engine knows whether the lanes are its own.
    check("the second one knows the pairing", (await asks(pub2, c2, "/api/controller/lanes")).status === 200);
    check("it has started no lane of the first one", !(await lanesOf(pub2)).includes(lane), await lanesOf(pub2));
    const refused = await asks(pub2, c2, "/api/controller/spawn", {});
    check("and starts no controller lane of its own", refused.status === 503, await refused.text());
    check("the first one still runs its lane, and its pairing still has it", (await lanesOf(pub)).includes(lane) && readFileSync(join(data, "controller-pairings.json"), "utf8").includes(lane));
    check("a pairing is ended in the first one", (await post("/api/controller/unpair", { name: "c2" })).ok);
    check("and its token is refused by the second one at once", (await asks(pub2, c2, "/api/controller/lanes")).status === 403);
    check("the second one saves a pairing of its own", (await asks(pub2, UI, "/api/controller/pair", { name: "c3", workspace: ws })).ok);
    check("which does not bring the ended one back", pairings().includes("c3") && !pairings().includes("c2") && (await asks(pub, c2, "/api/controller/lanes")).status === 403, pairings());
  } finally {
    door2.kill("SIGTERM");
    await door2.exited;
  }

  console.log("\na killed front door, and the next one at once");
  const last = socketFile();
  door.kill("SIGKILL");
  await door.exited;
  const killed = Date.now();
  door = start();
  listen();
  let oldEnd = 0;
  let waited = "";
  await until("the next engine", async () => {
    if (!oldEnd && !(await open(last))) oldEnd = Date.now() - killed;
    const r = await fetch(base + "/api/health").catch(() => null);
    if (r?.status === 503) { const e = await r.text(); if (e.includes("an earlier LUCID engine")) waited = e; }
    return r?.ok;
  });
  check(`the old engine ended after ${oldEnd} ms`, oldEnd > 0 && oldEnd < 5_000);
  check(`the next one waited for it: ${waited}`, waited);
  check("and listens on another file", socketFile() !== last && !(await open(last)));

  console.log("\nlock files that a killed engine left behind");
  // The engine before this one was killed. Its lock file for changes of the pairings is still there, and so is a file
  // that names a writer which is alive, written a moment ago.
  check("the killed engine's lock file is there", readdirSync(join(data, "locks")).includes("controller-pairings.json.lock"), readdirSync(join(data, "locks")));
  for (const f of ["controller-pairings.json.lock", "controller-lanes.json.lock"]) writeFileSync(join(data, f), JSON.stringify({ pid: 1, token: "x", ts: Date.now() }));
  const changed = Date.now();
  const c4 = String((await api("/api/controller/pair", { name: "c4", workspace: ws })).token);
  const firstLane = (await (await asks(pub, c4, "/api/controller/spawn", {})).json() as { data?: { lane?: { id?: string } } }).data?.lane?.id ?? "";
  check("a pairing is made and starts a lane", c4.startsWith("lucidctl_") && firstLane, firstLane);
  check("a pairing is ended", (await post("/api/controller/unpair", { name: "c3" })).ok && !pairings().includes("c3"), pairings());
  check(`these changes took ${Date.now() - changed} ms`, Date.now() - changed < 10_000);

  console.log("\nthe second LUCID takes the controller lanes over when the first one closes");
  const pub3 = await freePort();
  const door3 = start(pub3);
  void drain(door3.stdout, () => {});
  void drain(door3.stderr, () => {});
  try {
    await until("the second engine", async () => (await fetch(`http://127.0.0.1:${pub3}/api/health`).catch(() => null))?.ok);
    check("while the first one runs, the second starts no controller lane", (await asks(pub3, c4, "/api/controller/spawn", {})).status === 503);
    check("and still none 5 s later", await Bun.sleep(5_000).then(async () => (await asks(pub3, c4, "/api/controller/spawn", {})).status === 503));

    console.log("\nan orderly end");
    const next = socketFile();
    door.kill("SIGTERM");
    check("it ends well", (await door.exited) === 0);
    check("with its engine", !(await open(next)));

    const closed = Date.now();
    const lanes3 = await until("the second one to have the lanes", async () => {
      const r = await asks(pub3, c4, "/api/controller/lanes");
      const got = r.ok ? ((await r.json()) as { data: { lanes: { id: string }[] } }).data.lanes.map((l) => l.id) : [];
      return got.includes(firstLane) ? got : null;
    }, 20_000);
    check(`the second one brought the first one's lane back after ${Date.now() - closed} ms`, lanes3.includes(firstLane), lanes3);
    const more = await asks(pub3, c4, "/api/controller/spawn", {});
    check("and starts a controller lane of its own", more.status === 200, await more.text());
  } finally {
    door3.kill("SIGTERM");
    await door3.exited;
  }
  const own = err.split("\n").filter((l) => l.startsWith("[front-door]")).join("\n");
  check("no token, no query and no public port in the front door's own log", own && ![UI, AGENT, controller, "?", String(pub)].some((x) => own.includes(x)), own);
  console.log("\nall passed");
} catch (e) {
  console.error(out.slice(-2000), err.slice(-3000));
  throw e;
} finally {
  door.kill("SIGKILL");
  await door.exited;
  const last = socketFile();
  if (last) await until("the engine to end", async () => !(await open(last))).catch(() => {});
  if (holder) { try { process.kill(holder); } catch { /* it ended */ } }
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
}
