// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/fleet_engine_check.ts
//
// Drives the Fleet of the Rust app against the real engine (desktop/dev.ts) and the real omp, with the scripted
// model of the gate probe on loopback. Starts both in a temporary home, then runs the ignored test
// native/crates/lucid-ui/tests/fleet_engine.rs, which works the window: start an agent, watch it, answer it,
// stop it, open its changes, bring it back, remove it.
//
//   bun tools/fleet_engine_check.ts [port] [--keep]      (default port 7941; --keep leaves the folder)

import { mkdirSync, mkdtempSync, openSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { startFakeModel } from "../harness/omp/gate_probe/fake_model.ts";
import { gitExe } from "../harness/runs/sandbox_exec.ts";

const repo = resolve(import.meta.dir, "..");
const port = Number(process.argv.slice(2).find((a) => /^\d+$/.test(a)) ?? 7941);
const root = mkdtempSync(join(tmpdir(), "lucid-fleet-engine-"));
const home = join(root, "home");
const workspace = join(root, "workspace", "sample");
for (const d of [join(home, ".omp", "agent"), join(root, "data"), workspace]) mkdirSync(d, { recursive: true });
writeFileSync(join(workspace, "README.md"), "# sample\n");
for (const args of [["init", "-q", "-b", "main"], ["add", "-A"], ["commit", "-q", "-m", "sample"]]) {
  Bun.spawnSync([gitExe(), "-c", "user.name=Fleet", "-c", "user.email=fleet@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: workspace });
}

const model = startFakeModel(workspace);
writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  fake:\n    baseUrl: ${model.url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
writeFileSync(join(home, ".omp", "agent", "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n");
const settings = join(home, ".omp", "lucid-gui.json");
writeFileSync(settings, JSON.stringify({ workspace }));

const env: Record<string, string> = {
  PATH: process.env.PATH ?? "",
  HOME: home,
  USERPROFILE: home,
  PORT: String(port),
  TMPDIR: root,
  LUCID_DATA_ROOT: join(root, "data"),
  LUCID_GUI_SETTINGS_FILE: settings,
  LUCID_OMP_BIN: realpathSync(join(repo, "node_modules", ".bin", "omp")),
  LUCID_JOB_OS_TASKS: "0",
  HTTP_PROXY: "http://127.0.0.1:9",
  HTTPS_PROXY: "http://127.0.0.1:9",
  NO_PROXY: "127.0.0.1,localhost",
  OMP_DAEMON_IDLE_GRACE_MS: "500",
  OMP_DAEMON_RESUME_LEASE_GRACE_MS: "500",
};
const engine = Bun.spawn([process.execPath, join(repo, "desktop", "dev.ts")], {
  cwd: repo, env, stdin: "ignore", stdout: openSync(join(root, "engine.out.log"), "w"), stderr: openSync(join(root, "engine.err.log"), "w"),
});

let code = 1;
try {
  let token = "";
  for (const end = Date.now() + 120_000; !token && engine.exitCode === null && Date.now() < end; await Bun.sleep(300)) {
    const html = await fetch(`http://127.0.0.1:${port}/`).then((r) => r.text(), () => "");
    token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1] ?? "";
  }
  if (!token) throw new Error(`the engine did not start, see ${root}/engine.err.log`);
  const test = Bun.spawn(["cargo", "test", "--locked", "-p", "lucid-ui", "--features", "lucid-ui-kit/kittest", "--test", "fleet_engine", "--", "--ignored", "--nocapture"], {
    cwd: join(repo, "native"), stdio: ["ignore", "inherit", "inherit"],
    env: { ...process.env, LUCID_FLEET_ENGINE_PORT: String(port), LUCID_FLEET_ENGINE_TOKEN: token, LUCID_FLEET_ENGINE_WORKSPACE: workspace, LUCID_FLEET_ENGINE_SHOTS: root },
  });
  code = await test.exited;
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  const status = await fetch(`http://127.0.0.1:${port}/api/fleet/status`, { headers }).then((r) => r.json() as Promise<{ data?: { lanes?: { id: string }[] } } | null>);
  for (const lane of status?.data?.lanes ?? []) {
    await fetch(`http://127.0.0.1:${port}/api/fleet/stop`, { method: "POST", headers, body: JSON.stringify({ laneId: lane.id }) });
  }
} finally {
  engine.kill();
  await engine.exited;
  model.stop();
  if (process.argv.includes("--keep") || code !== 0) console.log(`left: ${root}`);
  else rmSync(root, { recursive: true, force: true });
}
process.exit(code);
