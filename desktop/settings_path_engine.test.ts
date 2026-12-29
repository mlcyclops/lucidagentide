// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The settings path through the REAL engine (desktop/dev.ts): one engine owns the settings file, a second one with a
// data root of its own sends it what its routes change. Home, data roots and the file are in a temporary folder.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { discoveryDir, discoveryPath, readDiscovery } from "./engine_discovery.ts";
import { SETTINGS_OWNER_DOWN, SETTINGS_TOKEN_HEADER } from "./settings_path.ts";

const REPO = join(import.meta.dir, "..");
const TOKEN = "s".repeat(64);
interface Engine { proc: Bun.Subprocess; port: number; token: string }
let root = "";
let file = "";
const engines: Engine[] = [];

async function boot(name: string, more: Record<string, string>): Promise<Engine> {
  const data = join(root, name);
  mkdirSync(data);
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  const home = join(root, "home");
  const proc = Bun.spawn([process.execPath, "--preload", join(REPO, "desktop", "scripts", "settings_no_key_store.ts"), join(REPO, "desktop", "dev.ts")], {
    cwd: REPO, stdin: "ignore", stdout: "pipe", stderr: "ignore",
    env: { ...env, HOME: home, USERPROFILE: home, PORT: "0", LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: file, LUCID_OMP_BIN: join(root, "no-omp"), LUCID_JOB_OS_TASKS: "0", ...more },
  });
  let out = "";
  const text = new TextDecoder();
  for await (const c of proc.stdout) { out += text.decode(c, { stream: true }); if (/→ http:\/\/localhost:\d+\n/.test(out)) break; }
  const port = Number(/→ http:\/\/localhost:(\d+)\n/.exec(out)?.[1]);
  const token = readDiscovery(discoveryPath(discoveryDir({ LUCID_DATA_ROOT: data }, home), port))?.token;
  if (!token) throw new Error(`engine ${name} did not come up: ${out}`);
  const e = { proc, port, token };
  engines.push(e);
  return e;
}
const post = (e: Engine, path: string, body: unknown, headers: Record<string, string> = { "x-lucid-token": e.token }): Promise<Response> =>
  fetch(`http://127.0.0.1:${e.port}${path}`, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });
const get = async (e: Engine, path: string): Promise<any> => (await fetch(`http://127.0.0.1:${e.port}${path}`, { headers: { "x-lucid-token": e.token } })).json();
const onDisk = (): any => JSON.parse(readFileSync(file, "utf8"));

beforeAll(() => {
  root = mkdtempSync(join(tmpdir(), "lucid-settings-engine-"));
  for (const d of ["home", "ws"]) mkdirSync(join(root, d));
  file = join(root, "gui.json");
  writeFileSync(file, JSON.stringify({ workspace: join(root, "ws"), asksageOnly: true, theme: "start" }));
});
afterAll(async () => {
  for (const e of engines) { e.proc.kill("SIGKILL"); await e.proc.exited; }
  rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
});

test("a route of the second engine changes the file through the first, and says so when that one is gone", async () => {
  const owner = await boot("owner", { LUCID_SETTINGS_ROLE: "owner", LUCID_SETTINGS_TOKEN: TOKEN });
  const other = await boot("other", { LUCID_SETTINGS_ROLE: "sender", LUCID_SETTINGS_TOKEN: TOKEN, LUCID_SETTINGS_OWNER_URL: `http://127.0.0.1:${owner.port}/internal/settings/change` });

  expect(await (await post(other, "/api/settings", { theme: "from-other" })).json()).toMatchObject({ ok: true, data: { theme: "from-other" } });
  expect(onDisk().theme).toBe("from-other");
  expect(await (await post(owner, "/api/settings", { theme: "from-owner" })).json()).toMatchObject({ ok: true });
  expect((await get(other, "/api/settings")).data.theme).toBe("from-owner");

  // A security setting: the reply already carries the confirmed value, in both directions.
  for (const only of [false, true]) {
    expect(await (await post(other, "/api/asksage", { only })).json()).toMatchObject({ ok: true, data: { only } });
    expect(onDisk().asksageOnly).toBe(only);
  }

  const message = { v: 1, id: "x", expires: Date.now() + 60_000, changes: [{ path: ["theme"], from: "from-owner", to: "forged" }] };
  for (const headers of [{}, { "x-lucid-token": owner.token }, { [SETTINGS_TOKEN_HEADER]: owner.token }]) expect((await post(owner, "/internal/settings/change", message, headers as Record<string, string>)).status).toBe(403);
  expect((await post(other, "/internal/settings/change", message, { [SETTINGS_TOKEN_HEADER]: TOKEN })).status).toBe(404);
  expect(onDisk().theme).toBe("from-owner");

  // The owner does what its own route does after the same change: here it plans the operating system's tasks, and says so.
  const wakes = async (): Promise<number> => JSON.stringify((await get(owner, "/api/dev")).data.audit.events).split("run armed jobs while LUCID is closed").length - 1;
  expect((await post(owner, "/api/dev", { enabled: true })).status).toBe(200);
  const before = await wakes();
  const send = (id: string, change: object): Promise<Response> => post(owner, "/internal/settings/change", { v: 1, id, expires: Date.now() + 60_000, changes: [change] }, { [SETTINGS_TOKEN_HEADER]: TOKEN });
  expect((await send("wake", { path: ["jobsExternalWake"], to: true })).status).toBe(200);
  expect(await wakes()).toBe(before + 1);
  expect((await send("limit", { path: ["asksageLimit"], to: 5 })).status).toBe(200);
  expect(await wakes()).toBe(before + 1);

  owner.proc.kill("SIGKILL");
  await owner.proc.exited;
  expect(await (await post(other, "/api/settings", { theme: "lost" })).json()).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
  expect(onDisk().theme).toBe("from-owner");
  expect((await get(other, "/api/settings")).data.theme).toBe("from-owner");

  const off = post(other, "/api/asksage", { only: false });
  await Bun.sleep(1000);
  expect((await get(other, "/api/asksage")).data.only).toBe(true); // what counts until the owner has agreed
  const later = post(other, "/api/session-mode", { id: "s1", mode: "search" });
  expect(await (await off).json()).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
  expect(await (await later).json()).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
  expect(await (await post(other, "/api/fleet/auto", { on: true, acceptRisk: true })).json()).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN });
  expect(await (await post(other, "/api/ui/prefs", { key: "lucid.viz.v1", value: "x" })).json()).toEqual({ ok: false, error: SETTINGS_OWNER_DOWN }); // an ordinary setting: the server waits, not the route
  expect(onDisk()).toMatchObject({ asksageOnly: true, theme: "from-owner" });
  expect(onDisk().fleetAutoApprove).toBeUndefined();
}, 120_000);
