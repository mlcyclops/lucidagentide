// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/cli_attach_route.test.ts - P-TUI.1 acceptance A1-A3, against a REAL booted dev.ts engine over HTTP.
// POST /api/cli/attach opens only with the UI token in the x-lucid-token header (never `?t=`, never the agent
// token, never from a browser), mints a channel key for a live CLI pid, and hands back an env that carries no
// token. A request signed with that key reaches a channel route with a valid proof; a replay, a DELETE and a dead
// pid each end it. The agent token is read from inside the engine by a --preload probe (the engine never hands it
// out over HTTP), so the test can prove it never leaks into the attach env.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { spawn, type ChildProcess } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CHANNEL_ENV,
  CHANNEL_MAC_HEADER,
  CHANNEL_NONCE_HEADER,
  CHANNEL_PROOF_HEADER,
  CHANNEL_TIME_HEADER,
  channelProof,
  channelRequestMac,
  engineFetch,
} from "../harness/omp/engine_channel.ts";
import commitGateExtension from "../harness/omp/commit_gate_extension.ts";
import { discoveryDir, listDiscoveries } from "./engine_discovery.ts";
import { isolatedHome } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const ROOT = mkdtempSync(join(tmpdir(), "lucid-cli-attach-"));
const TOKEN_FILE = join(ROOT, "agent-token.txt");
const PRELOAD = join(ROOT, "probe.ts");
// Runs inside the engine process: once dev.ts has exported its agent-token URLs, write the token out.
writeFileSync(PRELOAD, `
const t = setInterval(() => {
  const u = process.env.LUCID_KB_RETRIEVE_URL;
  if (!u) return;
  const tok = new URL(u).searchParams.get("t");
  if (tok) { require("node:fs").writeFileSync(${JSON.stringify(TOKEN_FILE)}, tok); clearInterval(t); }
}, 50);
`);

// Isolated engine: its own home and data root, no inherited LUCID_* (packaged_boot.test.ts explains why).
const ENV: Record<string, string | undefined> = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^LUCID_/i.test(k)));
ENV.LUCID_DATA_ROOT = join(ROOT, "data");
const HOME = join(ROOT, "home");
Object.assign(ENV, isolatedHome(HOME));
for (const dir of [HOME, ENV.LUCID_DATA_ROOT]) mkdirSync(dir);
// A port the OS just handed out, so a busy random port cannot fail the boot (ENGINE_EXIT_PORT_BUSY = 48).
const probe = Bun.serve({ port: 0, fetch: () => new Response() });
const PORT = probe.port!;
probe.stop(true);
ENV.PORT = String(PORT);
const BASE = `http://127.0.0.1:${PORT}`;

let engine: ChildProcess | null = null;
let engineOut = "";
let UI = "";
let AGENT = "";
const sleepers: ChildProcess[] = [];

beforeAll(async () => {
  engine = spawn(process.execPath, ["--preload", PRELOAD, join(REPO, "desktop", "dev.ts")], { cwd: REPO, env: ENV, stdio: ["ignore", "pipe", "pipe"] });
  engine.stdout?.on("data", (d) => { engineOut += String(d); });
  engine.stderr?.on("data", (d) => { engineOut += String(d); });
  const published = discoveryDir(ENV, HOME);
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline && engine.exitCode === null) {
    const found = listDiscoveries(published).find((f) => f.discovery.port === PORT);
    if (found && existsSync(TOKEN_FILE)) {
      UI = found.discovery.token;
      AGENT = readFileSync(TOKEN_FILE, "utf8").trim();
      try { if ((await fetch(`${BASE}/api/health`)).ok) return; } catch { /* not listening yet */ }
    }
    await Bun.sleep(250); // real engine boot: polling its discovery file, no event to await
  }
  throw new Error(`engine did not boot (exit=${engine.exitCode}):\n${engineOut.slice(-2000)}`);
}, 90_000);

afterAll(async () => {
  for (const s of sleepers) try { s.kill("SIGKILL"); } catch { /* gone */ }
  const gone = engine && engine.exitCode === null ? new Promise((done) => engine!.once("exit", done)) : null;
  try { engine?.kill(); } catch { /* gone */ }
  await gone; // Windows keeps the files of a running program
  rmSync(ROOT, { recursive: true, force: true });
});

/** A live process the test owns, standing in for the CLI's omp. */
function liveProc(): ChildProcess {
  const p = spawn("sleep", ["300"], { stdio: "ignore" });
  sleepers.push(p);
  return p;
}
async function deadPid(): Promise<number> {
  const p = spawn("true", [], { stdio: "ignore" });
  const pid = p.pid!;
  await once(p, "exit");
  return pid;
}

const ATTACH = "/api/cli/attach";
/** ADR-R012 point 10: the route's earlier path, which the TypeScript launcher still posts to. */
const OLD_ATTACH = "/api/tui/attach";
function attach(pid: number, headers: Record<string, string> = { "x-lucid-token": UI }, query = "", path = ATTACH): Promise<Response> {
  return fetch(`${BASE}${path}${query}`, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify({ pid }) });
}
interface Attached { clientId: string; env: Record<string, string>; capabilities: Record<string, unknown> }
async function attachOk(pid: number): Promise<Attached> {
  const res = await attach(pid);
  const text = await res.text();
  expect(res.status, text).toBe(200);
  const j = JSON.parse(text);
  return (j.data ?? j) as Attached;
}
function detach(clientId: string): Promise<Response> {
  return fetch(`${BASE}${ATTACH}`, { method: "DELETE", headers: { "content-type": "application/json", "x-lucid-token": UI }, body: JSON.stringify({ clientId }) });
}

/** One signed channel request; `nonce` fixed lets the caller replay the identical request. */
async function signed(key: string, path: string, nonce = randomBytes(16).toString("hex"), time = String(Date.now())): Promise<{ status: number; proofOk: boolean; nonce: string; time: string }> {
  const mac = channelRequestMac(key, nonce, "GET", path, time, Buffer.alloc(0));
  const res = await fetch(`${BASE}${path}`, { headers: { [CHANNEL_NONCE_HEADER]: nonce, [CHANNEL_TIME_HEADER]: time, [CHANNEL_MAC_HEADER]: mac } });
  const body = Buffer.from(await res.arrayBuffer());
  const proof = res.headers.get(CHANNEL_PROOF_HEADER);
  return { status: res.status, proofOk: proof === channelProof(key, mac, res.status, body), nonce, time };
}

describe("A1: POST /api/cli/attach admits only the UI header token from a non-browser caller", () => {
  test("no token -> 403", async () => {
    expect((await attach(liveProc().pid!, {})).status).toBe(403);
  });
  test("agent token (header or ?t=) -> 403", async () => {
    expect(AGENT).toMatch(/^[0-9a-f]{64}$/);
    const pid = liveProc().pid!;
    expect((await attach(pid, { "x-lucid-token": AGENT })).status).toBe(403);
    expect((await attach(pid, {}, `?t=${AGENT}`)).status).toBe(403);
  });
  test("UI token in ?t= without the header -> 403", async () => {
    expect((await attach(liveProc().pid!, {}, `?t=${encodeURIComponent(UI)}`)).status).toBe(403);
  });
  test("browser Origin / Sec-Fetch with a valid UI token -> 403", async () => {
    const pid = liveProc().pid!;
    expect((await attach(pid, { "x-lucid-token": UI, origin: "http://evil.example" })).status).toBe(403);
    expect((await attach(pid, { "x-lucid-token": UI, origin: BASE })).status).toBe(403);
    expect((await attach(pid, { "x-lucid-token": UI, "sec-fetch-site": "cross-site", "sec-fetch-mode": "cors" })).status).toBe(403);
  });
  test("valid -> 200: clientId, channel key, token-free engine URLs, no token anywhere", async () => {
    const a = await attachOk(liveProc().pid!);
    expect(a.clientId).toMatch(/^cli-/);
    expect(a.env[CHANNEL_ENV]).toMatch(/^[0-9a-f]{64}$/);
    expect(a.env.LUCID_INTERJECT_TARGET).toBe(a.clientId);
    const kb = a.env.LUCID_KB_RETRIEVE_URL;
    expect(kb).toBeString();
    expect(new URL(kb!).pathname).toBe("/api/kb/retrieve");
    expect(new URL(kb!).searchParams.get("t") ?? "").toBe("");
    for (const [k, v] of Object.entries(a.env)) {
      expect(String(v).includes(AGENT), `${k} carries the agent token`).toBe(false);
      expect(String(v).includes(UI), `${k} carries the UI token`).toBe(false);
    }
    expect(typeof a.capabilities).toBe("object");
    await detach(a.clientId);
  });
  test("the earlier path /api/tui/attach is answered with the same checks", async () => {
    const pid = liveProc().pid!;
    expect((await attach(pid, {}, "", OLD_ATTACH)).status).toBe(403);
    expect((await attach(pid, {}, `?t=${encodeURIComponent(UI)}`, OLD_ATTACH)).status).toBe(403);
    expect((await attach(pid, { "x-lucid-token": UI, origin: BASE }, "", OLD_ATTACH)).status).toBe(403);
    const res = await attach(pid, undefined, "", OLD_ATTACH);
    expect(res.status).toBe(200);
    const a = await res.json() as Attached;
    expect(a.clientId).toMatch(/^cli-/);
    const del = await fetch(`${BASE}${OLD_ATTACH}`, { method: "DELETE", headers: { "content-type": "application/json", "x-lucid-token": UI }, body: JSON.stringify({ clientId: a.clientId }) });
    expect(await del.json()).toEqual({ ok: true, remaining: 0 });
  });
});

describe("A2/A3: the minted channel key, its replay, its revocation and its pid", () => {
  test("signed request to /api/fleet/status succeeds with a valid proof (and via engineFetch on kb/retrieve)", async () => {
    const a = await attachOk(liveProc().pid!);
    const r = await signed(a.env[CHANNEL_ENV]!, "/api/fleet/status");
    expect(r.status).toBe(200);
    expect(r.proofOk).toBe(true);
    const kb = await engineFetch(a.env.LUCID_KB_RETRIEVE_URL!, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ query: "anything" }) }, { [CHANNEL_ENV]: a.env[CHANNEL_ENV] });
    expect(kb.status).not.toBe(403); // engineFetch verified the proof, else it throws
    await detach(a.clientId);
  });
  test("a command longer than a URL may be is judged by the checkout gate", async () => {
    const { env } = await attachOk(liveProc().pid!);
    const names = ["LUCID_INTERJECT_TARGET", "LUCID_CHECKOUT_GATE_URL", CHANNEL_ENV];
    const before = names.map((n) => process.env[n]);
    const write = process.stderr.write;
    let said = "";
    let asked: ((event: unknown) => Promise<unknown>) | undefined;
    try {
      for (const n of names) process.env[n] = env[n];
      process.stderr.write = ((chunk: unknown) => { said += String(chunk); return true; }) as typeof process.stderr.write;
      // omp's ExtensionAPI is a library type far wider than the one seam this extension uses.
      commitGateExtension({ on: (_: string, h: typeof asked) => { asked = h; } } as unknown as Parameters<typeof commitGateExtension>[0]);
      expect(await asked!({ type: "tool_call", toolCallId: "1", toolName: "bash", input: { command: `git status # ${"x".repeat(100_000)}` } })).toBeUndefined();
      expect(said).toBe(""); // allowed by the engine's answer, not because it could not be asked
    } finally {
      process.stderr.write = write;
      names.forEach((n, i) => { const v = before[i]; if (v === undefined) delete process.env[n]; else process.env[n] = v; });
    }
  }, 20_000);

  test("the identical request replayed -> 403", async () => {
    const a = await attachOk(liveProc().pid!);
    const key = a.env[CHANNEL_ENV]!;
    const first = await signed(key, "/api/fleet/status");
    expect(first.status).toBe(200);
    expect((await signed(key, "/api/fleet/status", first.nonce, first.time)).status).toBe(403);
    await detach(a.clientId);
  });
  test("after DELETE /api/cli/attach -> 403", async () => {
    const a = await attachOk(liveProc().pid!);
    const key = a.env[CHANNEL_ENV]!;
    expect((await signed(key, "/api/fleet/status")).status).toBe(200);
    const del = await detach(a.clientId);
    expect([200, 204]).toContain(del.status);
    expect((await signed(key, "/api/fleet/status")).status).toBe(403);
  });
  test("DELETE needs the UI header token too", async () => {
    const a = await attachOk(liveProc().pid!);
    const res = await fetch(`${BASE}${ATTACH}`, { method: "DELETE", headers: { "content-type": "application/json", "x-lucid-token": AGENT }, body: JSON.stringify({ clientId: a.clientId }) });
    expect(res.status).toBe(403);
    expect((await signed(a.env[CHANNEL_ENV]!, "/api/fleet/status")).status).toBe(200);
    await detach(a.clientId);
  });
  test("after the registered pid dies -> 403", async () => {
    const p = liveProc();
    const a = await attachOk(p.pid!);
    const key = a.env[CHANNEL_ENV]!;
    expect((await signed(key, "/api/fleet/status")).status).toBe(200);
    p.kill("SIGKILL");
    await once(p, "exit");
    expect((await signed(key, "/api/fleet/status")).status).toBe(403);
  });
  test("A3: a pid that is not alive at registration is refused", async () => {
    // The route exists (a live pid attaches), and a dead or bogus pid is a client error, never a 404 or a 200.
    const live = await attachOk(liveProc().pid!);
    await detach(live.clientId);
    for (const pid of [await deadPid(), -1, 0]) {
      const res = await attach(pid);
      expect([400, 403, 409, 410, 422]).toContain(res.status);
    }
  });
  // POSIX only: the uid lookup (`ps -o uid`) and the EPERM-on-kill(pid, 0) case do not exist on Windows.
  test.skipIf(process.platform === "win32")("A3: a pid that is alive but owned by another user is refused", async () => {
    // A root-owned process above pid 1 (pid 1 is refused on its own): kill(pid, 0) is EPERM for a non-root run, so
    // it is alive, but it is not a process this user's CLI could be.
    expect(process.getuid?.()).not.toBe(0);
    const ps = Bun.spawnSync(["ps", "-axo", "pid=,uid="]).stdout.toString();
    const pid = ps.split("\n").map((l) => l.trim().split(/\s+/).map(Number)).find(([p, u]) => p! > 1 && u === 0)?.[0];
    if (pid === undefined) return; // a container where every process is this user's: nothing foreign to refuse
    const res = await attach(pid);
    expect([400, 403, 409, 410, 422]).toContain(res.status);
  });
});
