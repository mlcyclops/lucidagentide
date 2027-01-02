// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/job_cli_accept.test.ts - P-WAKE.1 (ADR-0483) acceptance tests from the owner review of PR #771
// (emertins, 2026-12-07) for `lucid job wake`: a packaged install starts bin/lucid-engine (never
// `lucid <bunfs>/desktop/dev.ts`), discovery also searches the desktop app's userData dir, and a CLI that
// started the engine keeps it up while ANY job is running or waiting.

import { describe, expect, test } from "bun:test";
import { join } from "node:path";
import { runJobCli, wakeDiscoveryDirs, wakeEngineSpawn } from "./job_cli.ts";

describe("which engine a wake starts", () => {
  test("packaged (compiled bin/lucid, virtual import.meta.dir): bin/lucid-engine, no dev.ts", () => {
    // join() normalizes to native separators, as the code under test does (win32: backslashes).
    const repo = join("/Applications/LucidAgentIDE.app/Contents/Resources/repo");
    const s = wakeEngineSpawn({ execPath: join(repo, "bin", "lucid"), importMetaDir: "/$bunfs/root/harness/launcher", exists: (p) => p === join(repo, "bin", "lucid-engine"), platform: "darwin" });
    expect(s.cmd).toBe(join(repo, "bin", "lucid-engine"));
    expect(s.args.some((a) => a.includes("dev.ts"))).toBe(false);
    expect(s.cwd).toBe(repo);
  });
  test("packaged win32: lucid-engine.exe", () => {
    const repo = "C:/Program Files/LucidAgentIDE/resources/repo";
    const s = wakeEngineSpawn({ execPath: join(repo, "bin", "lucid.exe"), importMetaDir: "B:/~BUN/root", exists: (p) => p === join(repo, "bin", "lucid-engine.exe"), platform: "win32" });
    expect(s.cmd).toBe(join(repo, "bin", "lucid-engine.exe"));
  });
  test("source checkout: bun runs desktop/dev.ts from the repo, not the CLI binary's own argv", () => {
    const repo = join("/src/lucid");
    const s = wakeEngineSpawn({ execPath: "/usr/local/bin/bun", importMetaDir: join(repo, "harness", "launcher"), exists: (p) => p === join(repo, "desktop", "renderer") || p === join(repo, "desktop", "dev.ts"), platform: "darwin", bun: "/usr/local/bin/bun" });
    expect(s.cmd).toBe("/usr/local/bin/bun");
    expect(s.args.join(" ")).toContain("desktop/dev.ts");
    expect(s.cwd).toBe(repo);
  });
});

describe("where a wake looks for a running engine", () => {
  test("no LUCID_DATA_ROOT (an OS task): the desktop app's userData dir is searched, as well as ~/.omp", () => {
    const home = "/Users/u";
    const ud = join(home, "Library", "Application Support", "lucidagentide-desktop");
    const dirs = wakeDiscoveryDirs({}, "darwin", home, (p) => p === ud);
    expect(dirs).toContain(ud);
    expect(dirs).toContain(join(home, ".omp"));
  });
  test("LUCID_DATA_ROOT set: that dir comes first", () => {
    expect(wakeDiscoveryDirs({ LUCID_DATA_ROOT: "/data" }, "linux", "/home/u", () => true)[0]).toBe("/data");
  });
});

describe("an engine this CLI started stays up while any job needs it", () => {
  test("own job done, another running then waiting: stop only once nothing is owed", async () => {
    const polls = [
      { running: ["job_b"], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "ok" }] },
      { running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "waiting" }] },
      { running: [], jobs: [{ id: "job_a", lastOutcome: "ok" }, { id: "job_b", lastOutcome: "ok" }] },
    ];
    let polled = 0;
    let stoppedAfter = -1;
    const fetchMock = (async (url: string) => {
      if (String(url).endsWith("/wake")) return new Response(JSON.stringify({ ok: true, data: { fireAt: 0 } }));
      const p = polls[Math.min(polled, polls.length - 1)]!;
      polled++;
      return new Response(JSON.stringify({ ok: true, data: { ...p, uiAttached: false } }));
    }) as unknown as typeof fetch;
    let t = 0;
    const code = await runJobCli(["wake", "job_a"], {}, {
      engines: async function* () { yield { engine: { port: 1, token: "t" }, stop: async () => { stoppedAfter = polled; } }; },
      nonce: () => "n",
      fetch: fetchMock,
      sleep: async () => {},
      now: () => (t += 1000),
      out: () => {},
    });
    expect(code).toBe(0);
    expect(stoppedAfter).toBe(3);
  });
});
