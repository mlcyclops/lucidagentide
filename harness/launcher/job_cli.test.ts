// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli.test.ts - P-WAKE.1 (ADR-0483): where `lucid job wake` looks for an engine, what it
// starts when none answers, how long it keeps a started engine up, and how it stops it.

import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { discoveryDir, discoveryPath, engineFilesDir, listDiscoveries, pidAlive, writeDiscovery } from "../../desktop/engine_discovery.ts";
import { publishTokenDiscovery } from "../../desktop/job_wake.ts";
import { isolatedHome, POSIX_MODES } from "../../desktop/scripts/demo_fake_omp.ts";
import { endpointPath } from "../omp/engine_endpoint.ts";
import { isAllowedRequest, reqShape } from "../../desktop/origin_guard.ts";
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
  test("the engine's front gate lets the shutdown through", async () => {
    const { promise: exited, resolve: exit } = Promise.withResolvers<void>();
    const child = { exitCode: null, exited, kill: () => { exit(); } };
    using server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: (req, srv) => {
      if (!isAllowedRequest(reqShape(req), srv.port!)) return new Response("forbidden", { status: 403 });
      exit();
      return Response.json({ ok: true });
    } });
    expect(await shutdownEngine({ port: server.port!, token: "TOK" }, child, { graceMs: 1000 })).toBe("shutdown");
  });
  test("an engine that does not exit in time is killed", async () => {
    const { promise: exited, resolve: exit } = Promise.withResolvers<void>();
    const child = { exitCode: null, exited, kill: () => { exit(); } };
    const how = await shutdownEngine(engine, child, { fetch: (async () => { throw new Error("refused"); }) as unknown as typeof fetch, graceMs: 5 });
    expect(how).toBe("killed");
  });
});

describe("a joined engine that ended before the wake reached it", () => {
  test("attaches once more and wakes the job there", async () => {
    const out: string[] = [];
    const asked: string[] = [];
    let attached = 0;
    const code = await runJobCli(["wake", "job_a"], {}, {
      attach: async () => ({ engine: { port: ++attached, token: "t" }, stop: null }),
      nonce: () => "N", out: (l) => { out.push(l); },
      fetch: (async (url: string) => {
        asked.push(new URL(url).port);
        if (asked.length === 1) throw new Error("connection refused");
        return Response.json({ ok: false, refused: "unknown" });
      }) as unknown as typeof fetch,
    });
    expect({ code, asked, out }).toEqual({ code: 3, asked: ["1", "2"], out: [JSON.stringify({ ok: false, refused: "unknown" })] });
  });
});

describe("`lucid job wake` starting a real engine", () => {
  const cleanup: (() => unknown)[] = [];
  afterEach(async () => { for (const c of cleanup.splice(0).reverse()) await c(); });
  /** A temporary home and data folder. A wake of an unknown job runs there as a process of its own: Bun keeps the home
   *  folder it started with. */
  function newHome() {
    const root = mkdtempSync(join(tmpdir(), "lucid-wake-"));
    cleanup.push(() => rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 }));
    const [home, data] = ["home", "data"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string];
    const env = (more: Record<string, string>) => {
      const e: Record<string, string> = {};
      for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) e[k] = v;
      return Object.assign(e, isolatedHome(home), { XDG_CONFIG_HOME: join(home, ".config"), APPDATA: join(home, "AppData"), LUCID_DATA_ROOT: data, LUCID_OMP_BIN: join(root, "no-omp"), LUCID_JOB_OS_TASKS: "0" }, more);
    };
    const spawn = (args: string[], more: Record<string, string>) => {
      const proc = Bun.spawn([process.execPath, ...args], { env: env(more), stdin: "ignore", stdout: "pipe", stderr: "pipe" });
      cleanup.push(async () => { proc.kill(); await proc.exited; });
      return proc;
    };
    const wake = (more: Record<string, string> = {}) => {
      const proc = spawn([join(import.meta.dir, "lucid_acp.ts"), "job", "wake", "job_none"], more);
      const answer = new Response(proc.stdout).json() as Promise<{ ok: boolean; refused?: string; error?: string }>;
      const done = Promise.all([answer, proc.exited]).then(([body, code]) => ({ code, body }));
      return { proc, done };
    };
    /** The token files of this home whose engine process runs. */
    const engines = () => listDiscoveries(discoveryDir({ LUCID_DATA_ROOT: data }, home)).filter((e) => pidAlive(e.discovery.pid));
    return { home, data, spawn, wake, engines };
  }
  const UNKNOWN = { code: 3, body: { ok: false, refused: "unknown" } };
  /** A port nothing listens on: the default one may be the user's app's. */
  const freePort = () => { const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() }); const port = s.port!; void s.stop(true); return port; };

  test("with something else in the place of ~/.lucid-engine it names it and starts nothing", async () => {
    const h = newHome();
    writeFileSync(engineFilesDir(h.home), "");
    const r = await h.wake().done;
    expect(r).toEqual({ code: 1, body: { ok: false, error: `no engine: ${engineFilesDir(h.home)} is not a folder; remove it` } });
    expect(readdirSync(h.data).filter((n) => n !== "omp-start")).toEqual([]); // the launcher's start folder; no engine wrote here
  }, 90_000);

  test.skipIf(!POSIX_MODES || process.getuid?.() === 0)("a token folder of this data folder that cannot be written is named, and nothing starts", async () => {
    const h = newHome();
    const dir = discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home);
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    chmodSync(dir, 0o500);
    cleanup.push(() => chmodSync(dir, 0o700));
    const r = await h.wake({ PORT: String(freePort()) }).done;
    expect(r.code).toBe(1);
    expect(r.body.error).toStartWith("no engine: ");
    expect(r.body.error).toContain(dir);
    expect(readdirSync(h.data).filter((n) => n !== "omp-start")).toEqual([]);
  }, 90_000);

  test("while another program holds the port PORT names, its engine comes up on a free one, without lane holders", async () => {
    const h = newHome();
    const held = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response() });
    cleanup.push(() => held.stop(true));
    expect(await h.wake({ PORT: String(held.port), LUCID_HOLDER_BIN: "/bin/true" }).done).toMatchObject(UNKNOWN);
    expect(existsSync(endpointPath(join(h.data, "lane-holders")))).toBe(false);
  }, 90_000);

  test("an engine that holds the port and can be joined is used, and not stopped", async () => {
    const h = newHome();
    const port = freePort();
    const engine = h.spawn([join(import.meta.dir, "..", "..", "desktop", "dev.ts")], { PORT: String(port) });
    void new Response(engine.stderr).text();
    void new Response(engine.stdout).text();
    while (!h.engines().length && engine.exitCode === null) await Bun.sleep(100); // a real engine boots: there is no event to await
    expect(await h.wake({ PORT: String(port) }).done).toMatchObject(UNKNOWN);
    expect(engine.exitCode).toBeNull();
    expect((await fetch(`http://127.0.0.1:${port}/api/health`)).ok).toBe(true);
  }, 90_000);

  // The holder of the port publishes only once the wake has its own engine started: the wake's first look finds nothing.
  // Linux only: the wake's children are read from /proc.
  test.skipIf(process.platform !== "linux").each([["after its engine found the port held", true], ["while its engine still boots", false]] as const)(
    "an engine that publishes %s is joined, and not stopped", async (_name, afterExit) => {
      const h = newHome();
      const nonce = "n".repeat(32);
      const asked: string[] = [];
      const held = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: (req) => {
        const path = new URL(req.url).pathname;
        if (path === "/api/health") return Response.json({ ok: true, nonce });
        asked.push(path);
        return Response.json({ ok: false, refused: "unknown" });
      } });
      cleanup.push(() => held.stop(true));
      const w = h.wake({ PORT: String(held.port) });
      const started = () => {
        try {
          return readdirSync(`/proc/${w.proc.pid}/task`).flatMap((t) => readFileSync(`/proc/${w.proc.pid}/task/${t}/children`, "utf8").split(" ").filter(Boolean))
            .filter((pid) => readFileSync(`/proc/${pid}/cmdline`, "utf8").includes("dev.ts"));
        } catch { return []; } // gone between the two reads
      };
      while (!started().length && w.proc.exitCode === null) await Bun.sleep(5);
      if (afterExit) while (started().some((pid) => !/^\d+ \(.*\) Z/.test(readFileSync(`/proc/${pid}/stat`, "utf8"))) && w.proc.exitCode === null) await Bun.sleep(5);
      const dir = discoveryDir({ LUCID_DATA_ROOT: h.data }, h.home);
      writeDiscovery(discoveryPath(dir, held.port!), { v: 1, pid: process.pid, port: held.port!, nonce, version: "test", flavor: "lucid", startedAt: new Date().toISOString(), token: "t" });
      expect(await w.done).toMatchObject(UNKNOWN);
      expect(asked).toEqual(["/api/jobs/job_none/wake"]); // no shutdown
      expect(h.engines().map((e) => e.discovery.port)).toEqual([held.port!]); // and no engine of the wake's beside it
    }, 90_000);

  test("two wakes started together on one data folder share one engine at a time, and both answer", async () => {
    const h = newHome();
    for (let round = 0; round < 5; round++) {
      const port = String(freePort());
      const both = Promise.all([h.wake({ PORT: port }).done, h.wake({ PORT: port }).done]);
      let most = 0;
      const look = setInterval(() => { most = Math.max(most, h.engines().length); }, 20);
      const r = await both.finally(() => clearInterval(look));
      expect({ round, r }).toMatchObject({ round, r: [UNKNOWN, UNKNOWN] });
      expect({ round, most }).toEqual({ round, most: 1 });
    }
  }, 240_000);
});

describe("P1: the engine a wake spawns never publishes its UI token in ~/.omp", () => {
  const home = "/home/u";
  const app = join(home, ".config", "lucidagentide-desktop");
  test("it is marked (only it accepts the wake's shutdown), rooted at the desktop app's data root, on the caller's port", () => {
    const caller = { HOME: "/h", PORT: "5400", LUCID_ENGINE_WAKE_SPAWNED: "0", LUCID_DATA_ROOT: join(home, ".omp") };
    expect(wakeSpawnEnv(caller, app)).toEqual({ HOME: "/h", PORT: "5400", LUCID_DATA_ROOT: app, LUCID_ENGINE_WAKE_SPAWNED: "1" });
    // The second try, with the port held: a free one, and the lanes stay with the engine that has them.
    expect(wakeSpawnEnv(caller, app, true)).toEqual({ HOME: "/h", PORT: "0", LUCID_LANE_HOLDERS: "0", LUCID_DATA_ROOT: app, LUCID_ENGINE_WAKE_SPAWNED: "1" });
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
