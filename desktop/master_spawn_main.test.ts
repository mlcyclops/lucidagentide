// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/master_spawn_main.test.ts - P-TUI.1: the GUI master an Electron-launched engine (HAS_MAIN, LUCID_MAIN_TOKEN
// set at start) spawns loads the browser and the secret intake extensions. dev.ts reads LUCID_MAIN_TOKEN once and
// removes it from process.env, so anything that decides "is there a GUI window" later must get HAS_MAIN from dev.ts,
// not from the env. Black box: a real dev.ts boots with LUCID_MAIN_TOKEN, a stand-in omp records the argv the
// master spawn hands it, and GET /api/config makes the engine start its master.

import { afterAll, expect, test } from "bun:test";
import { spawn, type ChildProcess } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const REPO = join(import.meta.dir, "..");
const ROOT = mkdtempSync(join(tmpdir(), "lucid-master-main-"));
const ARGV_OUT = join(ROOT, "argv.txt");
const FAKE_OMP = join(ROOT, "omp");
// Answers the version probe; any other call records its argv (one per line) and fails the handshake.
writeFileSync(FAKE_OMP, `#!/bin/sh
if [ "$1" = "--version" ]; then echo "omp 99.0.0"; exit 0; fi
for a in "$@"; do printf '%s\\n' "$a"; done > ${JSON.stringify(ARGV_OUT)}
exit 1
`);
chmodSync(FAKE_OMP, 0o755);

const MAIN_TOKEN = "f".repeat(64);
let engine: ChildProcess | null = null;
afterAll(() => {
  try { engine?.kill(); } catch { /* gone */ }
  rmSync(ROOT, { recursive: true, force: true });
});

test("an engine started with LUCID_MAIN_TOKEN spawns its GUI master with the browser and secret intake extensions", async () => {
  const probe = Bun.serve({ port: 0, fetch: () => new Response() });
  const port = probe.port!;
  probe.stop(true);
  const env: Record<string, string | undefined> = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^LUCID_/i.test(k))) as Record<string, string | undefined>;
  Object.assign(env, { LUCID_DATA_ROOT: join(ROOT, "data"), LUCID_OMP_BIN: FAKE_OMP, LUCID_MAIN_TOKEN: MAIN_TOKEN, PORT: String(port) });
  let out = "";
  engine = spawn(process.execPath, [join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdio: ["ignore", "pipe", "pipe"] });
  engine.stdout?.on("data", (d) => { out += String(d); });
  engine.stderr?.on("data", (d) => { out += String(d); });

  const base = `http://127.0.0.1:${port}`;
  const deadline = Date.now() + 60_000;
  let asked = false;
  while (Date.now() < deadline && engine.exitCode === null && !existsSync(ARGV_OUT)) {
    if (!asked) {
      try { asked = (await fetch(`${base}/api/config`, { headers: { "x-lucid-token": MAIN_TOKEN } })).status !== 0; } catch { /* not listening yet */ }
    }
    await Bun.sleep(250); // a real engine boot and a real child spawn: polling the file the stand-in omp writes
  }
  if (!existsSync(ARGV_OUT)) throw new Error(`the engine never spawned its master (exit=${engine.exitCode}):\n${out.slice(-2000)}`);

  const argv = readFileSync(ARGV_OUT, "utf8").split("\n");
  expect(argv).toContain("acp");
  expect(argv.some((a) => a.endsWith("security_extension.ts"))).toBe(true); // the master argv was captured
  expect(argv.some((a) => a.endsWith("browser_extension.ts"))).toBe(true);
  expect(argv.some((a) => a.endsWith("secret_intake_extension.ts"))).toBe(true);
}, 90_000);
