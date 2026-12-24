// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/omp_folders.test.ts - every start of omp names the user's omp folder and profile (P-GATE.2, ADR-0853), and the
// probe of an omp ends on time.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { resolveOmpBin } from "./omp_bin.ts";
import { probeAsync } from "./omp_engine.ts";
import { inWorkspace, ompFolders, startEnv } from "./start_folder.ts";

const root = mkdtempSync(join(tmpdir(), "lucid-omp-folders-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const home = (name: string, files: Record<string, string> = {}): string => {
  const h = join(root, name);
  mkdirSync(h, { recursive: true });
  for (const [f, text] of Object.entries(files)) { mkdirSync(dirname(join(h, f)), { recursive: true }); writeFileSync(join(h, f), text); }
  return h;
};

describe("the user's omp folder and profile", () => {
  test("nothing set: omp's own defaults, by name", () => {
    const h = home("plain");
    expect(ompFolders({}, h)).toEqual({ env: { PI_CONFIG_DIR: ".omp", PI_CODING_AGENT_DIR: join(h, ".omp", "agent"), OMP_PROFILE: "default" }, agentDir: join(h, ".omp", "agent") });
    const env = startEnv({});
    expect([env.PI_CODING_AGENT_DIR, env.OMP_PROFILE, env.PI_CONFIG_DIR].every(Boolean)).toBe(true);
  });

  test("the home folder is the one of the start's environment", () => {
    const h = home("other");
    expect(startEnv(process.platform === "win32" ? { USERPROFILE: h } : { HOME: h }).PI_CODING_AGENT_DIR).toBe(join(h, ".omp", "agent"));
  });

  test("what the user started with stays", () => {
    const h = home("given");
    expect(ompFolders({ PI_CODING_AGENT_DIR: "/mine", PI_CONFIG_DIR: ".other" }, h).env).toEqual({ PI_CONFIG_DIR: ".other", PI_CODING_AGENT_DIR: "/mine", OMP_PROFILE: "default" });
    expect(ompFolders({ PI_PROFILE: "work" }, h)).toEqual({ env: { PI_CONFIG_DIR: ".omp", PI_CODING_AGENT_DIR: join(h, ".omp", "agent"), OMP_PROFILE: "work" }, agentDir: join(h, ".omp", "profiles", "work", "agent") });
  });

  test("and so does what his own env files say, in omp's order", () => {
    const h = home("files", { ".env": "OMP_PROFILE=late\nPI_CODING_AGENT_DIR=${HOME}/agent\n", ".omp/.env": "OMP_PROFILE=work\n" });
    expect(ompFolders({ HOME: h }, h).env).toMatchObject({ OMP_PROFILE: "work", PI_CODING_AGENT_DIR: `${h}/agent` }); // the file's own text
  });
});

test("text after `--` is not read for a folder", () => {
  expect(inWorkspace(["-p", "--", "--cwd=/x"], "/ws")).toEqual(["--cwd", resolve("/ws"), "-p", "--", "--cwd=/x"]);
});

describe.skipIf(process.platform === "win32")("an omp that is asked for its version", () => {
  test("a child of it that keeps the output open does not hold the answer up", async () => {
    const omp = join(home("slow"), "omp");
    writeFileSync(omp, "#!/bin/sh\nsleep 20 &\nexit 0\n", { mode: 0o755 });
    const t = performance.now();
    expect(await probeAsync(omp, 300)).toEqual({ untested: "unknown" });
    expect(performance.now() - t).toBeLessThan(5000);
  });

  test("when only an untested version is there, the resolution has the text for the user", () => {
    const r = resolveOmpBin({ home: "/h", exeSuffix: "", join, pathBin: "/usr/bin/omp" }, (c) => (c === "/usr/bin/omp" ? { untested: "20.0.0" } : false));
    expect(r.refusal).toMatch(/omp 20\.0\.0 \(\/usr\/bin\/omp\).*Reinstall/);
  });
});
