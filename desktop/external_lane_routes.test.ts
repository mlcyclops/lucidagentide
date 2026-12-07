// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-XCLI.1 (ADR-0791): the outside-agent routes. Only the UI header token opens them (never the agent token, never
// `?t=`), the switch is off by default and persists when the user turns it on, and under a managed policy file the
// switch is refused and Start refuses with the org's reason. Every path is a temp dir; the OS key store is a fake.

import { afterAll, afterEach, beforeEach, describe, expect, test } from "bun:test";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { _setVaultBackendForTest, type OsKeyStore } from "./engine_vault.ts";
import { EXTERNAL_LANE_ROUTES, handleExternalLaneRoutes } from "./external_lane_routes.ts";
import { __resetManagedCache } from "./managed_config.ts";

const ENV_KEYS = ["LUCID_GUI_SETTINGS_FILE", "LUCID_ENGINE_VAULT_DIR", "LUCID_MANAGED_CONFIG"] as const;
const ENV_BEFORE = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
const dirs: string[] = [];
let root = "";
beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "lucid-xcli-routes-"));
  dirs.push(root);
  process.env.LUCID_GUI_SETTINGS_FILE = join(root, "lucid-gui.json");
  delete process.env.LUCID_ENGINE_VAULT_DIR;
  delete process.env.LUCID_MANAGED_CONFIG;
  __resetManagedCache();
  let held: Buffer | null = randomBytes(32);
  const store: OsKeyStore = { kind: "dpapi", read: () => (held ? Buffer.from(held) : { missing: "absent" }), create: (k: Buffer) => { held = Buffer.from(k); return true; } };
  _setVaultBackendForTest(() => store);
});
afterEach(() => { _setVaultBackendForTest(null); __resetManagedCache(); });
afterAll(() => {
  for (const k of ENV_KEYS) { const v = ENV_BEFORE[k]; if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const UI = "ui-token-0123456789abcdef0123456789abcdef";
const AGENT = "agent-token-0123456789abcdef0123456789ab";

function req(path: string, body?: unknown, headers: Record<string, string> = { "x-lucid-token": UI }): Request {
  return new Request(`http://127.0.0.1:1${path}`, { method: body === undefined ? "GET" : "POST", headers: { "content-type": "application/json", ...headers }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });
}
async function call(path: string, body?: unknown) {
  const res = await handleExternalLaneRoutes(req(path, body), path, { uiToken: UI });
  return { status: res!.status, json: await res!.json() };
}

describe("outside-agent routes", () => {
  test("only the UI header token opens them; other paths pass through", async () => {
    for (const p of EXTERNAL_LANE_ROUTES) {
      expect((await handleExternalLaneRoutes(req(p, undefined, { "x-lucid-token": AGENT }), p, { uiToken: UI }))!.status).toBe(403);
      expect((await handleExternalLaneRoutes(req(p, undefined, {}), p, { uiToken: UI }))!.status).toBe(403);
      expect((await handleExternalLaneRoutes(new Request(`http://127.0.0.1:1${p}?t=${UI}`), p, { uiToken: UI }))!.status).toBe(403);
    }
    expect(await handleExternalLaneRoutes(req("/api/fleet/spawn"), "/api/fleet/spawn", { uiToken: UI })).toBeNull();
  });

  test("off by default; the user's switch persists; Start is refused while off", async () => {
    const first = await call("/api/xagents");
    expect(first.json.data.policy).toMatchObject({ allowed: false, managed: false, enabled: false });
    expect(first.json.data.agents.map((a: { id: string }) => a.id)).toEqual(["claude", "gemini", "codex"]);
    const spawn = await call("/api/xagents/spawn", { agentId: "claude" });
    expect(spawn.status).toBe(409);
    expect(spawn.json.error).toContain("off");
    expect((await call("/api/xagents/enabled", { enabled: true })).json.data.policy).toMatchObject({ allowed: true, enabled: true });
    expect((await call("/api/xagents")).json.data.policy.enabled).toBe(true);
    expect((await call("/api/xagents/enabled", { enabled: false })).json.data.policy).toMatchObject({ allowed: false, enabled: false });
  });

  test("a managed policy file that has not allowed outside agents locks the switch and refuses Start", async () => {
    const policy = join(root, "managed-config.json");
    writeFileSync(policy, JSON.stringify({ orgName: "Acme", externalAgents: { allow: true }, security: { exec: { requireIsolation: true } } }));
    process.env.LUCID_MANAGED_CONFIG = policy;
    __resetManagedCache();
    const view = (await call("/api/xagents")).json.data.policy;
    expect(view).toMatchObject({ allowed: false, managed: true, org: "Acme" });
    expect(view.reason).toContain("isolated command execution");
    const flip = await call("/api/xagents/enabled", { enabled: true });
    expect(flip.status).toBe(403);
    expect(flip.json.error).toBe(view.reason);
    const spawn = await call("/api/xagents/spawn", { agentId: "claude" });
    expect(spawn.status).toBe(409);
    expect(spawn.json.error).toBe(view.reason);
  });

  test("P-TERM.2: Start in terminal is refused while outside agents are off, and with the reason when the org turned the terminal off", async () => {
    const off = await call("/api/xagents/terminal", { agentId: "codex" });
    expect(off.status).toBe(409);
    expect(off.json.error).toContain("off");
    const policy = join(root, "managed-config.json");
    writeFileSync(policy, JSON.stringify({ orgName: "Acme", externalAgents: { allow: true }, terminal: { allow: false } }));
    process.env.LUCID_MANAGED_CONFIG = policy;
    __resetManagedCache();
    expect((await call("/api/xagents/enabled", { enabled: true })).json.data.policy).toMatchObject({ allowed: true });
    const view = (await call("/api/xagents")).json.data;
    expect(view.terminal).toBe("Acme turned the built-in terminal off.");
    const start = await call("/api/xagents/terminal", { agentId: "codex" });
    expect(start.status).toBe(409);
    expect(start.json.error).toBe("Acme turned the built-in terminal off.");
  });

  test("lane actions need a well-formed lane id", async () => {
    expect((await call("/api/xagents/handoff", { laneId: "../x" })).status).toBe(400);
    expect((await call("/api/xagents/prompt", { laneId: "../x", text: "hi" })).status).toBe(400);
    const gone = await call("/api/xagents/stop", { laneId: "xlane-00000000" });
    expect(gone.json.ok).toBe(false);
    expect(typeof gone.json.error).toBe("string");
  });
});
