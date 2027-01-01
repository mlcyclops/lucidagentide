// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/preview_launch_route.test.ts - POST /api/preview/electron-launch against a booted dev.ts engine: the app
// it starts gets the environment without the engine's own names and without credential names.

import { afterAll, describe, expect, test } from "bun:test";
import { spawn, type ChildProcess } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { discoveryDir, listDiscoveries } from "./engine_discovery.ts";
import { isolatedHome } from "./scripts/demo_fake_omp.ts";

const REPO = join(import.meta.dir, "..");
const ROOT = mkdtempSync(join(tmpdir(), "lucid-launch-route-"));
const HOME = join(ROOT, "home");
const APP = join(ROOT, "app");
const SEEN = join(APP, "env.out");
let engine: ChildProcess | null = null;

afterAll(() => {
  try { engine?.kill(); } catch { /* gone */ }
  rmSync(ROOT, { recursive: true, force: true });
});

describe.skipIf(process.platform !== "linux")("an app started from Preview", () => {
  test("gets no engine variable and no credential name", async () => {
    // A stand-in for the app's Electron that writes down what it was given.
    const dist = join(APP, "node_modules", "electron", "dist");
    mkdirSync(dist, { recursive: true });
    writeFileSync(join(APP, "package.json"), JSON.stringify({ devDependencies: { electron: "0" } }));
    writeFileSync(join(APP, "index.html"), "<p>app</p>");
    writeFileSync(join(dist, "electron"), "#!/bin/sh\nenv > env.tmp && mv env.tmp env.out\n");
    chmodSync(join(dist, "electron"), 0o755);

    const env: Record<string, string | undefined> = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^LUCID_/i.test(k)));
    Object.assign(env, isolatedHome(HOME), { LUCID_DATA_ROOT: join(ROOT, "data"), SMTP_PASS: "made-up", SYSTEM_ACCESSTOKEN: "made-up", DATABASE_URL: "made-up-url" });
    for (const dir of [HOME, join(ROOT, "data")]) mkdirSync(dir);
    const probe = Bun.serve({ port: 0, fetch: () => new Response() });
    const port = probe.port!;
    probe.stop(true);
    env.PORT = String(port);

    let out = "";
    engine = spawn(process.execPath, [join(REPO, "desktop", "dev.ts")], { cwd: REPO, env, stdio: ["ignore", "pipe", "pipe"] });
    engine.stdout?.on("data", (d) => { out += String(d); });
    engine.stderr?.on("data", (d) => { out += String(d); });
    let token = "";
    const booted = Date.now() + 60_000;
    while (!token && Date.now() < booted && engine.exitCode === null) {
      const found = listDiscoveries(discoveryDir(env, HOME)).find((f) => f.discovery.port === port);
      if (found) { try { if ((await fetch(`http://127.0.0.1:${port}/api/health`)).ok) token = found.discovery.token; } catch { /* not listening yet */ } }
      if (!token) await Bun.sleep(250); // real engine boot: polling its discovery file, no event to await
    }
    if (!token) throw new Error(`engine did not boot:\n${out.slice(-2000)}`);

    const res = await fetch(`http://127.0.0.1:${port}/api/preview/electron-launch`, {
      method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify({ path: join(APP, "index.html") }),
    });
    expect(await res.json()).toMatchObject({ ok: true, data: { launched: true, via: "app-local" } });
    const written = Date.now() + 20_000;
    while (!existsSync(SEEN) && Date.now() < written) await Bun.sleep(50); // a separate process writes the file
    const names = readFileSync(SEEN, "utf8").split("\n").map((line) => line.split("=")[0]);
    expect(names).toContain("HOME");
    expect(names).toContain("DATABASE_URL");
    for (const name of ["SMTP_PASS", "SYSTEM_ACCESSTOKEN", "LUCID_DATA_ROOT"]) expect(names).not.toContain(name);
  }, 120_000);
});
