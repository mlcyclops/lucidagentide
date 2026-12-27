// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/tui_attach.test.ts - P-TUI.1 acceptance A5, A6, A7 at the launcher.
// A5: `--no-engine` or LUCID_TUI_ENGINE=0 gives exactly today's argv and env (no channel, no engine).
// A6: attach mode keeps the fail-closed start: a dead scanner or a missing gate never starts omp or an engine.
// A7: on a headless engine the TUI loads no browser and no secret intake extension, and says so in ONE stderr line.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assets, buildTuiArgs, preflight, runTui, type SpawnFn } from "./lucid_acp.ts";
import { attachEngine, tuiEngineWanted } from "./tui_attach.ts";
import { NoopBackend, type BackendResolution } from "../runs/sandbox_exec.ts";
import { ompHeadLength } from "../../desktop/omp_bin.ts";
import type { EngineDiscovery } from "../../desktop/engine_discovery.ts";

const okProbe = async () => ({ ok: true });
const deadProbe = async () => ({ ok: false, reason: "scanner sidecar unavailable: exited code=1" });
const NOOP_SANDBOX: BackendResolution = { ok: true, backend: new NoopBackend(), disclosed: true };
const ompArgs = (args: string[]): string[] => args.slice(ompHeadLength(["omp", ...args], process.platform) - 1);

const dirs: string[] = [];
afterAll(() => { for (const d of dirs) rmSync(d, { recursive: true, force: true }); });
/** An empty data root: no engine to find, and any engine the launcher started would write its discovery file here. */
function emptyRoot(): string {
  const d = mkdtempSync(join(tmpdir(), "lucid-tui-attach-"));
  dirs.push(d);
  return d;
}

function spawnSpy() {
  const calls: { args: string[]; env: Record<string, string | undefined> }[] = [];
  const fn: SpawnFn = (_cmd, args, o) => {
    calls.push({ args: ompArgs(args), env: o.env });
    return { on(ev: string, cb: (a: unknown) => void) { if (ev === "exit") queueMicrotask(() => cb(0)); } };
  };
  return { fn, calls };
}

/** Today's argv (pre-P-TUI.1 buildTuiArgs, no engine) for this checkout, as runTui assembles it. */
function todayArgs(env: Record<string, string | undefined>, passthru: string[]): string[] {
  const a = assets();
  const wantWelcome = !/^(off|0|false)$/i.test((env.LUCID_WELCOME ?? "").trim());
  return buildTuiArgs({
    gate: a.gate,
    asksage: existsSync(a.asksage) ? a.asksage : undefined,
    azureEntra: existsSync(a.azureEntra) ? a.azureEntra : undefined,
    mcpResultGate: existsSync(a.mcpResultGate) ? a.mcpResultGate : undefined,
    lucidTheme: existsSync(a.lucidTheme) ? a.lucidTheme : undefined,
    lucidWelcome: wantWelcome && existsSync(a.lucidWelcome) ? a.lucidWelcome : undefined,
    quietConfig: wantWelcome && existsSync(a.lucidTuiConfig) ? a.lucidTuiConfig : undefined,
    passthru,
  });
}

describe("A5: --no-engine / LUCID_TUI_ENGINE=0 keep today's behavior", () => {
  test("tuiEngineWanted: default on; LUCID_TUI_ENGINE=0 off; --no-engine off and stripped", () => {
    expect(tuiEngineWanted({}, ["-p", "hi"])).toEqual({ wanted: true, passthru: ["-p", "hi"] });
    expect(tuiEngineWanted({ LUCID_TUI_ENGINE: "0" }, ["-p", "hi"])).toEqual({ wanted: false, passthru: ["-p", "hi"] });
    expect(tuiEngineWanted({}, ["--no-engine", "-p", "hi"])).toEqual({ wanted: false, passthru: ["-p", "hi"] });
  });

  test("buildTuiArgs without engineExtensions is byte-identical to today", () => {
    const a = assets("/repo");
    const o = { gate: a.gate, asksage: a.asksage, mcpResultGate: a.mcpResultGate, lucidTheme: a.lucidTheme, passthru: ["--model", "haiku"] };
    expect(buildTuiArgs(o)).toEqual(buildTuiArgs({ ...o, engineExtensions: undefined }));
    expect(buildTuiArgs(o).slice(0, 2)).toEqual(["-e", a.gate]);
  });

  for (const [label, env, passthru] of [
    ["LUCID_TUI_ENGINE=0", { LUCID_TUI_ENGINE: "0" }, ["--model", "haiku"]],
    ["--no-engine", {}, ["--no-engine", "--model", "haiku"]],
  ] as const) {
    test(`runTui with ${label}: today's argv, env as given, no engine started`, async () => {
      const root = emptyRoot();
      const e: Record<string, string | undefined> = { ...env, LUCID_DATA_ROOT: root, HOME: root };
      const before = { ...e };
      const spy = spawnSpy();
      const code = await runTui({ scannerProbe: okProbe, spawnFn: spy.fn, env: e, passthru: [...passthru], sandbox: NOOP_SANDBOX, stderr: () => {} });
      expect(code).toBe(0);
      expect(spy.calls.length).toBe(1);
      // Ruling 3: today's argv plus exactly one `--config harness/omp/cache_config.yml`, nothing else.
      const got = spy.calls[0]!.args;
      const cache = join(assets().repo, "harness", "omp", "cache_config.yml");
      const at = got.flatMap((v, i) => (v === "--config" && got[i + 1] === cache ? [i] : []));
      expect(at.length).toBe(1);
      expect([...got.slice(0, at[0]), ...got.slice(at[0]! + 2)]).toEqual(todayArgs(e, ["--model", "haiku"]));
      expect(spy.calls[0]!.env.LUCID_LANE_CHANNEL).toBeUndefined();
      for (const k of Object.keys(spy.calls[0]!.env)) if (/^LUCID_.*_URL$/.test(k)) throw new Error(`engine URL ${k} leaked into no-engine mode`);
      expect(e).toEqual(before);
      expect(readdirSync(root).filter((f) => f.startsWith("engine-"))).toEqual([]);
    });
  }
});

describe("A6: attach mode stays fail-closed", () => {
  test("dead scanner: returns 1, omp never spawned, no engine started", async () => {
    const root = emptyRoot();
    const spy = spawnSpy();
    let err = "";
    const code = await runTui({ scannerProbe: deadProbe, spawnFn: spy.fn, env: { LUCID_DATA_ROOT: root, HOME: root }, sandbox: NOOP_SANDBOX, stderr: (s) => (err += s) });
    expect(code).toBe(1);
    expect(spy.calls.length).toBe(0);
    expect(err).toMatch(/FAIL-CLOSED/);
    expect(readdirSync(root).filter((f) => f.startsWith("engine-"))).toEqual([]);
  });

  test("attached: an engine address the terminal was not given is not taken from the shell it was started in", async () => {
    const root = emptyRoot();
    const spy = spawnSpy();
    const env = { LUCID_DATA_ROOT: root, HOME: root, LUCID_WEB_READ_URL: "http://127.0.0.1:1/web?t=AGENT", LUCID_FLEET_STATUS_URL: "http://127.0.0.1:1/fleet?t=AGENT" };
    const attach = async () => ({ env: { LUCID_FLEET_STATUS_URL: "http://127.0.0.1:2/fleet?t=" }, extArgs: ["-e", assets().gate], notices: [], secretNotice: null, detach: async () => {} });
    expect(await runTui({ attach, scannerProbe: okProbe, spawnFn: spy.fn, env, sandbox: NOOP_SANDBOX, stderr: () => {} })).toBe(0);
    expect(spy.calls[0]!.env.LUCID_WEB_READ_URL).toBeUndefined();
    expect(spy.calls[0]!.env.LUCID_FLEET_STATUS_URL).toBe("http://127.0.0.1:2/fleet?t=");
  });

  test("missing gate: preflight refuses before any attach", async () => {
    const pf = await preflight({ gate: join(emptyRoot(), "no_such_gate.ts"), scannerProbe: okProbe });
    expect(pf.ok).toBe(false);
    expect(pf.reason).toMatch(/security gate extension missing/);
  });
});

describe("A7: a headless engine gets no browser and no secret intake, with one stderr notice", () => {
  const UI = "ui-token-0123456789abcdef0123456789abcdef";
  const KEY = "ab".repeat(32);
  const disc: EngineDiscovery = { v: 1, pid: process.pid, port: 5999, nonce: "n".repeat(32), version: "test", flavor: "lucid", startedAt: new Date().toISOString(), token: UI } as EngineDiscovery;

  function engineFake(capabilities: Record<string, boolean>) {
    const calls: { url: string; method: string; headers: Headers; body: string }[] = [];
    const fetchFn = (async (url: string | URL | Request, init: RequestInit = {}) => {
      calls.push({ url: String(url), method: (init.method ?? "GET").toUpperCase(), headers: new Headers(init.headers), body: String(init.body ?? "") });
      if ((init.method ?? "GET").toUpperCase() === "DELETE") return new Response(null, { status: 204 });
      return Response.json({
        clientId: "tui-abc123",
        env: { LUCID_LANE_CHANNEL: KEY, LUCID_INTERJECT_TARGET: "tui-abc123", LUCID_KB_RETRIEVE_URL: "http://127.0.0.1:5999/api/kb/retrieve?t=" },
        capabilities,
      });
    }) as unknown as typeof fetch;
    return { fetchFn, calls };
  }

  test("headless: extArgs carry no browser or secret intake, engine-backed ones load, exactly one notice", async () => {
    const eng = engineFake({ browser: false, secretIntake: false, creator: false, codeGraphAgent: false });
    let err = "";
    const r = await attachEngine({ env: { HOME: emptyRoot() }, repo: join(import.meta.dir, "..", ".."), gate: assets().gate, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn: eng.fetchFn });
    expect(r).not.toBeNull();
    const paths = r!.extArgs.filter((_, i) => i % 2 === 1);
    expect(r!.extArgs.filter((_, i) => i % 2 === 0).every((f) => f === "-e")).toBe(true);
    expect(paths[0]!.endsWith("security_extension.ts")).toBe(true);
    expect(paths.some((p) => p.endsWith("browser_extension.ts"))).toBe(false);
    expect(paths.some((p) => p.endsWith("secret_intake_extension.ts"))).toBe(false);
    expect(paths.some((p) => p.endsWith("sandbox_grant_extension.ts"))).toBe(false);
    expect(paths.some((p) => p.endsWith("knowledge_extension.ts"))).toBe(true);
    expect(paths.some((p) => p.endsWith("fleet_extension.ts"))).toBe(true);
    // The one notice reaches stderr here or comes back in `notices` for runTui to print: one line in total.
    const lines = [...err.split("\n").filter((l) => l.trim()), ...r!.notices];
    expect(lines.length).toBe(1);
    expect(lines[0]).toMatch(/browser/i);
    expect(lines[0]).toMatch(/secret/i);
    // the attach went with the UI token in the header, never in the URL, and the env carries no token
    const post = eng.calls.find((c) => c.method === "POST")!;
    expect(new URL(post.url).pathname).toBe("/api/tui/attach");
    expect(new URL(post.url).searchParams.get("t")).toBeNull();
    expect(post.headers.get("x-lucid-token")).toBe(UI);
    expect(JSON.parse(post.body)).toEqual({ pid: process.pid });
    expect(r!.env.LUCID_LANE_CHANNEL).toBe(KEY);
    for (const v of Object.values(r!.env)) expect(v.includes(UI)).toBe(false);
    await r!.detach();
    expect(eng.calls.some((c) => c.method === "DELETE" && new URL(c.url).pathname === "/api/tui/attach")).toBe(true);
  });

  test("GUI engine: browser loads, secret intake stays out (documented TUI exclusion), no notice", async () => {
    const eng = engineFake({ browser: true, secretIntake: true, creator: false, codeGraphAgent: false });
    let err = "";
    const r = await attachEngine({ env: { HOME: emptyRoot() }, repo: join(import.meta.dir, "..", ".."), gate: assets().gate, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn: eng.fetchFn });
    const paths = r!.extArgs.filter((_, i) => i % 2 === 1);
    expect(paths.some((p) => p.endsWith("browser_extension.ts"))).toBe(true);
    expect(paths.some((p) => p.endsWith("secret_intake_extension.ts"))).toBe(false);
    expect(err).toBe("");
    expect(r!.notices).toEqual([]);
    await r!.detach();
  });

  test("engine refuses the attach: null and one stderr line (the TUI then starts as today)", async () => {
    let err = "";
    const fetchFn = (async () => new Response("no", { status: 403 })) as unknown as typeof fetch;
    const r = await attachEngine({ env: { HOME: emptyRoot() }, repo: join(import.meta.dir, "..", ".."), gate: assets().gate, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn });
    expect(r).toBeNull();
    expect(err.split("\n").filter((l) => l.trim()).length).toBe(1);
  });
});
