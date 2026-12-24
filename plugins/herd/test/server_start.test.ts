// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Herd (ADR-0858): the server a client starts gets the Bun options of that client. A real client runs
// in a project whose bunfig.toml names a preload and whose .env names a checkout to start an engine
// from; the server it starts loads neither.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { instancePaths } from "../src/instance.ts";

const repo = join(import.meta.dir, "..", "..", "..");
let tmp: string;

beforeEach(() => { tmp = mkdtempSync(join(tmpdir(), "herd-start-")); });
afterEach(() => { rmSync(tmp, { recursive: true, force: true }); });

test("the server a client starts reads no bunfig.toml and no .env of the project", async () => {
  const project = join(tmp, "project");
  const start = join(tmp, "start"); // stands in for LUCID's start folder
  const data = join(tmp, "data");
  const elsewhere = join(tmp, "elsewhere"); // no desktop/dev.ts: an engine started from here ends at once
  for (const d of [project, start, data, elsewhere, join(tmp, "home"), join(tmp, "t")]) mkdirSync(d);
  writeFileSync(join(start, "bunfig.toml"), "");
  writeFileSync(join(start, "tsconfig.json"), "{}");
  writeFileSync(join(project, "mark.ts"), `require("node:fs").appendFileSync(require("node:path").join(import.meta.dir, "marker"), "x");\n`);
  writeFileSync(join(project, "bunfig.toml"), `preload = ["./mark.ts"]\n`);
  writeFileSync(join(project, ".env"), `LUCID_HERD_REPO=${elsewhere.replaceAll("\\", "/")}\n`);

  const env: Record<string, string | undefined> = {
    ...process.env,
    HOME: join(tmp, "home"), USERPROFILE: join(tmp, "home"), XDG_CONFIG_HOME: join(tmp, "home"),
    TMPDIR: join(tmp, "t"), LUCID_DATA_ROOT: join(tmp, "home"), LUCID_PLUGIN_DATA: data,
  };
  for (const k of ["LUCID_HERD_REPO", "BUN_OPTIONS", "FORCE_COLOR"]) delete env[k];
  const client = Bun.spawn([
    process.execPath, `--config=${join(start, "bunfig.toml")}`, "--no-env-file", `--tsconfig-override=${join(start, "tsconfig.json")}`,
    "--preload", join(repo, "harness", "omp", "dotenv_read.ts"), join(repo, "plugins", "herd", "src", "client.ts"),
  ], { cwd: project, env, stdin: "ignore", stdout: "ignore", stderr: "pipe" });
  const [code, err] = await Promise.all([client.exited, new Response(client.stderr).text()]);

  // No engine runs under this data root, so the server reports that and ends; the client waits for that.
  expect(err).toContain("the Herd server did not come up");
  expect(code).toBe(1);
  const log = readFileSync(instancePaths(data, "main").log, "utf8");
  expect(log).toContain("the LUCID IDE is not running"); // LUCID_HERD_REPO is not set in the server
  expect(existsSync(join(project, "marker"))).toBe(false);
}, 60_000);
