// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli.test.ts - P-WAKE.1 (ADR-0483): where `lucid job wake` looks for an engine, what it
// starts when none answers, how long it keeps a started engine up, and how it stops it.

import { describe, expect, test } from "bun:test";
import { join } from "node:path";
import { runJobCli, shutdownEngine, wakeDiscoveryDirs, wakeEngineSpawn } from "./job_cli.ts";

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

test("the engine a wake spawns is marked, so only it accepts the wake's shutdown", async () => {
  const { wakeSpawnEnv } = await import("./job_cli.ts");
  expect(wakeSpawnEnv({ HOME: "/h", LUCID_ENGINE_WAKE_SPAWNED: "0" })).toEqual({ HOME: "/h", LUCID_ENGINE_WAKE_SPAWNED: "1" });
});
