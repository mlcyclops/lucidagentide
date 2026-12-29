// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/tui_attach.test.ts - P-TUI.1 acceptance A5, A6, A7 at the launcher.
// A5: `--no-engine` or LUCID_TUI_ENGINE=0 gives exactly today's argv and env (no channel, no engine).
// A6: attach mode keeps the fail-closed start: a dead scanner or a missing gate never starts omp or an engine.
// A7: on a headless engine the TUI loads no browser and no secret intake extension, and says so in ONE stderr line.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { APPENDED_POLICY, assets, buildTuiArgs, preflight, runTui, type SpawnFn } from "./lucid_acp.ts";
import { attachEngine, tuiEngineWanted } from "./tui_attach.ts";
import { NoopBackend, type BackendResolution } from "../runs/sandbox_exec.ts";
import { ompHeadLength } from "../../desktop/omp_bin.ts";
import type { EngineDiscovery } from "../../desktop/engine_discovery.ts";

const okProbe = async () => ({ ok: true });
const deadProbe = async () => ({ ok: false, reason: "scanner sidecar unavailable: exited code=1" });
const NOOP_SANDBOX: BackendResolution = { ok: true, backend: new NoopBackend(), disclosed: true };
const ompArgs = (args: string[]): string[] => args.slice(ompHeadLength(["omp", ...args]) - 1);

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

/** Today's argv (no engine) for this checkout, as runTui assembles it. */
function todayArgs(env: Record<string, string | undefined>, passthru: string[]): string[] {
  return buildTuiArgs({ repo: assets().repo, welcome: !/^(off|0|false)$/i.test((env.LUCID_WELCOME ?? "").trim()), passthru });
}

describe("A5: --no-engine / LUCID_TUI_ENGINE=0 keep today's behavior", () => {
  test("tuiEngineWanted: default on; LUCID_TUI_ENGINE=0 off; --no-engine off and stripped", () => {
    expect(tuiEngineWanted({}, ["-p", "hi"])).toEqual({ wanted: true, passthru: ["-p", "hi"] });
    expect(tuiEngineWanted({ LUCID_TUI_ENGINE: "0" }, ["-p", "hi"])).toEqual({ wanted: false, passthru: ["-p", "hi"] });
    expect(tuiEngineWanted({}, ["--no-engine", "-p", "hi"])).toEqual({ wanted: false, passthru: ["-p", "hi"] });
  });

  test("buildTuiArgs without an engine session: the terminal session's extensions and the launcher policy", () => {
    const repo = assets().repo;
    const args = buildTuiArgs({ repo, passthru: ["--model", "haiku"] });
    expect(args).toEqual(buildTuiArgs({ repo, passthru: ["--model", "haiku"], engine: undefined }));
    const trusted = args.flatMap((x, i) => (x === "--trusted-extension" ? [basename(args[i + 1]!)] : []));
    expect(trusted[0]).toBe("security_extension.ts");
    expect(trusted).not.toContain("vault_redact_extension.ts");
    expect(args[args.indexOf("--append-system-prompt") + 1]).toBe(APPENDED_POLICY);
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
      // Ruling 3: today's argv, with exactly one `--config harness/omp/cache_config.yml`.
      const got = spy.calls[0]!.args;
      const cache = join(assets().repo, "harness", "omp", "cache_config.yml");
      const at = got.flatMap((v, i) => (v === "--config" && got[i + 1] === cache ? [i] : []));
      expect(at.length).toBe(1);
      expect(got.slice(0, 2)).toEqual(["--cwd", process.cwd()]); // ADR-0858: omp starts in LUCID's folder, then goes to the workspace
      expect(got.slice(2)).toEqual(todayArgs(e, ["--model", "haiku"]));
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
    const attach = async () => ({ env: { LUCID_FLEET_STATUS_URL: "http://127.0.0.1:2/fleet?t=" }, session: { protects: [], convenience: [] }, notices: [], secretNotice: null, detach: async () => {} });
    expect(await runTui({ attach, scannerProbe: okProbe, spawnFn: spy.fn, env, sandbox: NOOP_SANDBOX, stderr: () => {} })).toBe(0);
    expect(spy.calls[0]!.env.LUCID_WEB_READ_URL).toBeUndefined();
    expect(spy.calls[0]!.env.LUCID_FLEET_STATUS_URL).toBe("http://127.0.0.1:2/fleet?t=");
  });

  test("missing gate: preflight refuses before any attach", async () => {
    const pf = await preflight({ gate: join(emptyRoot(), "no_such_gate.ts"), scannerProbe: okProbe });
    expect(pf.ok).toBe(false);
    expect(pf.reason).toMatch(/did not load: no_such_gate/);
  });
});

describe("the engine lines of a session", () => {
  const LINES = ["[lucid tui] engine unavailable (x); starting without engine-backed tools\n", "notice\n", "secret notice\n"];
  const attach = async (o: { stderr: (s: string) => void }) => {
    o.stderr(LINES[0]!);
    return { env: {}, session: { protects: [], convenience: [] }, notices: [LINES[1]!], secretNotice: LINES[2]!, detach: async () => {} };
  };
  async function run(sandbox: BackendResolution) {
    const said: string[] = [];
    const spy = spawnSpy();
    const spawnFn: SpawnFn = (c, a, o) => { said.push("start"); return spy.fn(c, a, o); };
    const code = await runTui({ attach, scannerProbe: okProbe, spawnFn, env: {}, sandbox, stderr: (s) => said.push(s) });
    return { code, said };
  }

  test("a refused start prints none of them", async () => {
    const r = await run({ ok: false, reason: "no sandbox here" });
    expect(r.code).toBe(1);
    expect(r.said.join("")).toContain("no sandbox here");
    for (const line of LINES) expect(r.said).not.toContain(line);
    expect(r.said).not.toContain("start");
  });

  test("a started one prints all of them in order, before the start", async () => {
    const r = await run(NOOP_SANDBOX);
    expect(r.code).toBe(0);
    expect(r.said.slice(0, 3)).toEqual(LINES);
    expect(r.said.at(-1)).toBe("start");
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

  test("headless: the session carries no browser or secret intake, engine-backed ones load, exactly one notice", async () => {
    const eng = engineFake({ browser: false, secretIntake: false, creator: false, codeGraphAgent: false });
    let err = "";
    const r = await attachEngine({ env: { HOME: emptyRoot() }, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn: eng.fetchFn });
    expect(r).not.toBeNull();
    const paths = r!.session.convenience;
    expect(r!.session.protects).toContain("mcp_result_gate");
    expect(paths.some((p) => p === "browser_extension")).toBe(false);
    expect(paths.some((p) => p === "secret_intake_extension")).toBe(false);
    expect(paths.some((p) => p === "sandbox_grant_extension")).toBe(false);
    expect(paths.some((p) => p === "knowledge_extension")).toBe(true);
    expect(paths.some((p) => p === "fleet_extension")).toBe(true);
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
    const r = await attachEngine({ env: { HOME: emptyRoot() }, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn: eng.fetchFn });
    const paths = r!.session.convenience;
    expect(paths.some((p) => p === "browser_extension")).toBe(true);
    expect(paths.some((p) => p === "secret_intake_extension")).toBe(false);
    expect(err).toBe("");
    expect(r!.notices).toEqual([]);
    await r!.detach();
  });

  test("engine refuses the attach: null and one stderr line (the TUI then starts as today)", async () => {
    let err = "";
    const fetchFn = (async () => new Response("no", { status: 403 })) as unknown as typeof fetch;
    const r = await attachEngine({ env: { HOME: emptyRoot() }, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn });
    expect(r).toBeNull();
    expect(err.split("\n").filter((l) => l.trim()).length).toBe(1);
  });

  test("a running engine without the attach route (404): our own headless engine is started and attached", async () => {
    const own = { ...disc, port: 6111, token: "own-token-0123456789abcdef0123456789ab" } as EngineDiscovery;
    const eng = engineFake({ browser: false, secretIntake: false, creator: false, codeGraphAgent: false });
    const fetchFn = (async (url: string | URL | Request, init: RequestInit = {}) =>
      new URL(String(url)).port === "5999" ? new Response("not found", { status: 404 }) : eng.fetchFn(url, init)) as unknown as typeof fetch;
    let spawned = 0;
    let err = "";
    const r = await attachEngine({
      env: { HOME: emptyRoot() }, pid: process.pid, stderr: (s) => (err += s), find: async () => disc, fetchFn,
      spawnEngine: async () => { spawned++; return { engine: own, spawned: true, child: null }; },
    });
    expect(spawned).toBe(1);
    expect(r).not.toBeNull();
    const post = eng.calls.find((c) => c.method === "POST")!;
    expect(new URL(post.url).port).toBe("6111");
    expect(post.headers.get("x-lucid-token")).toBe(own.token);
    expect(err).not.toMatch(/unavailable/);
    await r!.detach();
    expect(eng.calls.some((c) => c.method === "DELETE" && new URL(c.url).port === "6111")).toBe(true);
  });

  test("a refusal other than 404 starts no second engine", async () => {
    let spawned = 0;
    const fetchFn = (async () => new Response("no", { status: 403 })) as unknown as typeof fetch;
    const r = await attachEngine({
      env: { HOME: emptyRoot() }, pid: process.pid, stderr: () => {}, find: async () => disc, fetchFn,
      spawnEngine: async () => { spawned++; return null; },
    });
    expect(r).toBeNull();
    expect(spawned).toBe(0);
  });
});
