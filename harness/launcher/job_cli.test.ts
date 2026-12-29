// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli.test.ts - P-WAKE.1 (ADR-0483): where `lucid job wake` looks for an engine, what it
// starts when none answers, how long it keeps a started engine up, and how it stops it.

import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { engineFilesDir } from "../../desktop/engine_discovery.ts";
import { publishTokenDiscovery } from "../../desktop/job_wake.ts";
import { isolatedHome } from "../../desktop/scripts/demo_fake_omp.ts";
import { runJobCli, shutdownEngine, wakeDataRoot, wakeDiscoveryDirs, wakeEngineSpawn, wakeSpawnEnv } from "./job_cli.ts";

describe("engine spawn", () => {
  const repo = join("/Applications/LUCID.app/Contents/Resources", "repo");
  test("a package without the engine binary falls back to the bundled bun on dev.ts, never the launcher itself", () => {
    const bun = join(repo, "..", "runtimes", "bun");
    const s = wakeEngineSpawn({ importMetaDir: "/$bunfs/root", execPath: join(repo, "bin", "lucid"), exists: (p) => p === bun, platform: "linux" });
    expect(s).toEqual({ cmd: bun, args: ["run", "desktop/dev.ts"], compiled: false, cwd: repo });
  });
  test("a source checkout runs bun on desktop/dev.ts, even when a built bin/lucid-engine sits there", () => {
    const s = wakeEngineSpawn({ importMetaDir: join("/src", "harness", "launcher"), execPath: "/usr/local/bin/bun", exists: () => true, platform: "darwin" });
    expect(s).toEqual({ cmd: "/usr/local/bin/bun", args: ["run", "desktop/dev.ts"], compiled: false, cwd: join("/src") });
  });
});

describe("discovery roots", () => {
  const home = "/home/u";
  test("an OS task (no LUCID_DATA_ROOT) searches the desktop app's userData before ~/.omp", () => {
    const mac = join(home, "Library", "Application Support", "lucidagentide-desktop");
    expect(wakeDiscoveryDirs({}, "darwin", home, (p) => p === mac)).toEqual([mac, join(home, ".omp")]);
    const win = join("C:/Users/u/AppData/Roaming", "lucidagentide-desktop");
    expect(wakeDiscoveryDirs({ APPDATA: "C:/Users/u/AppData/Roaming" }, "win32", home, (p) => p === win)).toEqual([win, join(home, ".omp")]);
  });
  test("LUCID_DATA_ROOT comes first; no app installed leaves ~/.omp alone", () => {
    expect(wakeDiscoveryDirs({ LUCID_DATA_ROOT: "/d" }, "linux", home, () => false)).toEqual(["/d", join(home, ".omp")]);
    expect(wakeDiscoveryDirs({}, "linux", home, () => false)).toEqual([join(home, ".omp")]);
  });
  test("a non-default LUCID_PORT instance and the Creator flavor are found too", () => {
    const base = join(home, ".config");
    const present = new Set(["lucidagentide-desktop", "lucidagentide-desktop-5400", "LucidCreator", "LucidCreator-5401"].map((n) => join(base, n)));
    const dirs = wakeDiscoveryDirs({}, "linux", home, (p) => present.has(p), () => ["lucidagentide-desktop", "lucidagentide-desktop-5400", "lucidagentide-desktop-old", "LucidCreator", "LucidCreator-5401", "other"]);
    expect(dirs).toEqual([...present, join(home, ".omp")]);
  });
});

describe("a started engine stays up for every job", () => {
  type Poll = { running?: string[]; jobs?: { id: string; maxMinutes?: number; lastOutcome?: string }[] };
  async function cli(poll: (n: number) => Poll) {
    const r = { polls: 0, stopped: false };
    const code = await runJobCli(["wake", "job_a"], {}, {
      attach: async () => ({ engine: { port: 1, token: "t" }, stop: async () => { r.stopped = true; } }),
      nonce: () => "N",
      fetch: (async (url: string) => (url.endsWith("/wake") ? Response.json({ ok: true, data: { fireAt: 0 } }) : Response.json({ ok: true, data: poll(++r.polls) }))) as unknown as typeof fetch,
      sleep: async () => {}, now: () => 0, out: () => {},
    });
    return { code, ...r };
  }
  test("another job still running keeps the engine up after this one ends", async () => {
    const r = await cli((n) => ({ running: n < 4 ? ["job_b"] : [], jobs: [{ id: "job_a", maxMinutes: 30, lastOutcome: "ok" }, { id: "job_b", maxMinutes: 30 }] }));
    expect(r.polls).toBe(4);
    expect(r.stopped).toBe(true);
  });
  test("another job waiting for a busy lane keeps the engine up", async () => {
    const r = await cli((n) => ({ running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", maxMinutes: 30, lastOutcome: n < 3 ? "waiting" : "ok" }] }));
    expect(r.polls).toBe(3);
  });
});

describe("stopping a started engine", () => {
  const engine = { port: 4242, token: "TOK" };
  test("posts the authenticated shutdown and waits for the exit; no kill", async () => {
    const calls: { url: string; headers: Record<string, string> }[] = [];
    let killed = false;
    const { promise: exited, resolve: exit } = Promise.withResolvers<void>();
    const child = { exitCode: null, exited, kill: () => { killed = true; } };
    const how = await shutdownEngine(engine, child, {
      fetch: (async (url: string, init?: RequestInit) => { calls.push({ url, headers: init?.headers as Record<string, string> }); exit(); return Response.json({ ok: true }); }) as unknown as typeof fetch,
    });
    expect(how).toBe("shutdown");
    expect(killed).toBe(false);
    expect(calls[0]!.url).toBe("http://127.0.0.1:4242/api/engine/shutdown");
    expect(calls[0]!.headers["x-lucid-token"]).toBe("TOK");
    expect(calls[0]!.headers["x-lucid-client"]).toBe("job-wake");
  });
  test("an engine that does not exit in time is killed", async () => {
    const { promise: exited, resolve: exit } = Promise.withResolvers<void>();
    const child = { exitCode: null, exited, kill: () => { exit(); } };
    const how = await shutdownEngine(engine, child, { fetch: (async () => { throw new Error("refused"); }) as unknown as typeof fetch, graceMs: 5 });
    expect(how).toBe("killed");
  });
});

describe("`lucid job wake` starting a real engine", () => {
  const cleanup: (() => unknown)[] = [];
  afterEach(async () => { for (const c of cleanup.splice(0).reverse()) await c(); });
  /** A temporary home and data folder, and a wake of an unknown job run there as a process of its own: Bun keeps the
   *  home folder it started with. */
  function newHome() {
    const root = mkdtempSync(join(tmpdir(), "lucid-wake-"));
    cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
    const [home, data] = ["home", "data"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string];
    const wake = async (more: Record<string, string> = {}) => {
      const env: Record<string, string> = {};
      for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
      Object.assign(env, isolatedHome(home), { XDG_CONFIG_HOME: join(home, ".config"), APPDATA: join(home, "AppData"), LUCID_DATA_ROOT: data, LUCID_OMP_BIN: join(root, "no-omp"), LUCID_JOB_OS_TASKS: "0", ...more });
      const proc = Bun.spawn([process.execPath, join(import.meta.dir, "lucid_acp.ts"), "job", "wake", "job_none"], { env, stdin: "ignore", stdout: "pipe", stderr: "pipe" });
      cleanup.push(async () => { proc.kill(); await proc.exited; });
      const [out, err, code] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text(), proc.exited]);
      return { code, out, err };
    };
    return { home, data, wake };
  }

  test("with something else in the place of ~/.lucid-engine it names it and starts nothing", async () => {
    const h = newHome();
    writeFileSync(engineFilesDir(h.home), "");
    const r = await h.wake();
    expect(r.out).toBe(`${JSON.stringify({ ok: false, error: `no engine: ${engineFilesDir(h.home)} is not a folder; remove it` })}\n`);
    expect(r.code).toBe(1);
    expect(readdirSync(h.data).filter((n) => n !== "omp-start")).toEqual([]); // the launcher's start folder; no engine wrote here
  }, 90_000);

  test("its engine comes up while another program holds the port PORT names", async () => {
    const h = newHome();
    const held = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
    cleanup.push(() => held.stop(true));
    const r = await h.wake({ PORT: String(held.port) });
    expect(JSON.parse(r.out)).toMatchObject({ ok: false, refused: "unknown" });
    expect(r.code).toBe(3);
  }, 90_000);
});

describe("P1: the engine a wake spawns never publishes its UI token in ~/.omp", () => {
  const home = "/home/u";
  const app = join(home, ".config", "lucidagentide-desktop");
  test("it is marked (only it accepts the wake's shutdown), rooted at the desktop app's data root and on a free port", () => {
    expect(wakeSpawnEnv({ HOME: "/h", PORT: "5319", LUCID_ENGINE_WAKE_SPAWNED: "0", LUCID_DATA_ROOT: join(home, ".omp") }, app)).toEqual({ HOME: "/h", PORT: "0", LUCID_DATA_ROOT: app, LUCID_ENGINE_WAKE_SPAWNED: "1" });
  });
  test("the data root is the app's userData, never ~/.omp; no app data means no engine is started", () => {
    expect(wakeDataRoot({}, "linux", home, (p) => p === app)).toBe(app);
    expect(wakeDataRoot({}, "linux", home, () => false)).toBeNull();
    expect(wakeDataRoot({ LUCID_DATA_ROOT: join(home, ".omp") }, "linux", home, () => true)).toBeNull();
    expect(wakeDataRoot({ LUCID_DATA_ROOT: "C:\\Users\\U\\.OMP\\" }, "win32", "C:\\Users\\u", () => true)).toBeNull();
  });
  test("the engine side refuses too: a wake-spawned engine writes no token file into ~/.omp or with no data root", () => {
    expect(publishTokenDiscovery({ wakeSpawned: true, dataRoot: join(home, ".omp"), home, platform: "linux" })).toBe(false);
    expect(publishTokenDiscovery({ wakeSpawned: true, dataRoot: undefined, home, platform: "linux" })).toBe(false);
    expect(publishTokenDiscovery({ wakeSpawned: true, dataRoot: app, home, platform: "linux" })).toBe(true);
    expect(publishTokenDiscovery({ wakeSpawned: false, dataRoot: undefined, home, platform: "linux" })).toBe(true); // a standalone dev run, as before
  });
});
