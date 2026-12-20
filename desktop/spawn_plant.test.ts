// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-SEC.SPAWNPATH1 (ADR-0833), the live class, as a real-process regression: on Windows a bare program name is looked
// up in the CHILD's working folder before PATH, and LUCID runs git and gh in folders an agent can write. Plant a
// git.exe and a gh.exe (copies of whoami.exe, whose output we know) in a temp folder, run LUCID's own git and gh
// helpers with that folder as the working folder, and prove the planted copies did not run.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { copyFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gitDirtyPaths } from "./checkout_registry.ts";
import { system32Exe } from "./exe_path.ts";
import { ghOut } from "./repo_collect.ts";
import { gitExe } from "../harness/runs/sandbox_exec.ts";

const WIN = process.platform === "win32";

describe.skipIf(!WIN)("a program planted in the spawn's working folder never runs", () => {
  let plant = "";
  let planted = ""; // what a planted copy prints
  beforeAll(() => {
    plant = mkdtempSync(join(tmpdir(), "lucid-plant-"));
    const whoami = system32Exe("whoami.exe");
    planted = Bun.spawnSync([whoami]).stdout.toString().trim();
    copyFileSync(whoami, join(plant, "git.exe"));
    copyFileSync(whoami, join(plant, "gh.exe"));
  });
  afterAll(() => rmSync(plant, { recursive: true, force: true }));

  test("the plant is live: a BARE name spawned there runs the planted copy (the class this closes)", () => {
    expect(planted.length).toBeGreaterThan(0);
    // No arguments: the planted whoami.exe rejects "--version" (stderr only), but bare it prints what `planted` holds.
    expect(Bun.spawnSync(["git"], { cwd: plant }).stdout.toString().trim()).toBe(planted);
  });

  test("LUCID's git: gitExe() is absolute, outside the plant, and runs the real git there", async () => {
    let git: string | null = null;
    try { git = gitExe(); } catch { /* no git on this host: nothing ran, which is also not the plant */ }
    if (git === null) return;
    expect(git.toLowerCase().startsWith(plant.toLowerCase())).toBe(false);
    const out = Bun.spawnSync([git, "--version"], { cwd: plant }).stdout.toString();
    expect(out).toStartWith("git version");
    expect(out).not.toContain(planted);
    // The real helper LUCID runs in a lane's folder: the plant is not a repo, so real git fails (null); the planted
    // whoami would have exited 0 and its output parsed as a dirty path.
    expect(await gitDirtyPaths(git, plant)).toBeNull();
  });

  test("LUCID's gh (repo_collect, in the user's repo): the planted gh.exe never answers", async () => {
    const r = await ghOut(plant, ["--version"]);
    expect(r.out).not.toContain(planted);
    if (r.ok) expect(r.out).toStartWith("gh version");
  });
});
