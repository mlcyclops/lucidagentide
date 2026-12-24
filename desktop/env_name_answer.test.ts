// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0849: a workspace secret whose name is not shaped like a credential reaches a session only after the
// user confirmed that exact name once. The answer is stored with the secret; only the user's own actions
// (saving the agent's request dialog, ticking an import row, answering the question) set it. Every path is
// a temp dir and the OS backend is the in-memory fake.

import { afterAll, afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { _setVaultBackendForTest, type OsKeyStore } from "./engine_vault.ts";
import { CollabHost, type HostTransport } from "./collab/host.ts";
import { globalEnvStates, mayUseGlobalEnv } from "./env_name_policy.ts";
import { envNameGroup, unusualSecretNameText, workspaceNameState } from "./env_name_reserved.ts";
import { secretUnusualText } from "./renderer/secret_intake.ts";
import { SecretIntake, type SecretIntakeDeps } from "./secret_intake.ts";
import { sealVaultBackup } from "./vault_backup.ts";
import { handleVaultBackupRoutes } from "./vault_backup_routes.ts";
import { _resetVaultEnvForTest, vaultRedactEnv } from "./vault_env.ts";
import { importEnvFile, workspaceSecretEnv, workspaceSecrets } from "./vault_env_import.ts";
import { afterWrite, handleVaultRoutes } from "./vault_routes.ts";
import { envNamesToastText } from "./renderer/vault_settings.ts";
import {
  vaultAnswerEnvNames, vaultExportEntries, vaultImportEntries, vaultList, vaultPut, vaultPutMany, workspaceRef, type VaultPutInput,
} from "./vault_store.ts";
import { setWorkspace } from "./workspace.ts";
import { envNameQuestionHtml, whereUsed } from "./renderer/vault_settings_view.ts";
import { importable, preselected, vaultEnvScanHtml, type EnvScan, type EnvScanRow } from "./renderer/vault_env_view.ts";

const ENV_KEYS = ["LUCID_GUI_SETTINGS_FILE", "LUCID_ENGINE_VAULT_DIR", "LUCID_OMP_MODELS_YAML", "LUCID_ACP_LOG"] as const;
const ENV_BEFORE = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
const dirs: string[] = [];
function scratch(): string {
  const root = mkdtempSync(join(tmpdir(), "lucid-env-answer-"));
  dirs.push(root);
  process.env.LUCID_GUI_SETTINGS_FILE = join(root, "lucid-gui.json");
  process.env.LUCID_OMP_MODELS_YAML = join(root, "models.yml");
  process.env.LUCID_ACP_LOG = join(root, "acp.log");
  delete process.env.LUCID_ENGINE_VAULT_DIR;
  let held: Buffer | null = null;
  const store: OsKeyStore = {
    kind: "dpapi",
    read: () => (held ? Buffer.from(held) : { missing: "absent" as const }),
    create: (k: Buffer) => { held = Buffer.from(k); return true; },
  };
  _setVaultBackendForTest(() => store);
  return root;
}
function workspace(root: string, name: string, env?: string): string {
  const ws = join(root, name);
  mkdirSync(ws, { recursive: true });
  if (env !== undefined) writeFileSync(join(ws, ".env"), env);
  return realpathSync(ws);
}
const put = (ws: string, name: string, value: string, extra: Partial<VaultPutInput> = {}) =>
  vaultPut({ ref: workspaceRef(ws, name), value, kind: "apikey", source: "typed", scope: { workspace: ws }, envName: name, ...extra });
const shownOf = (ws: string) => { const s = workspaceSecrets(ws); return s.pending.map((name, i) => ({ ref: s.pendingRefs[i]!, name })); };
const answerOf = (ref: string): unknown => vaultList().find((m) => m.ref === ref)?.nameAnswer;
afterEach(() => { _setVaultBackendForTest(null); _resetVaultEnvForTest(); });
afterAll(() => {
  for (const k of ENV_KEYS) { const v = ENV_BEFORE[k]; if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

describe("sessions", () => {
  test("a credential-shaped name goes in; any other name waits for the user's answer", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "STRIPE_SECRET_KEY", "value-one");
    put(ws, "DATABASE_URL", "value-two");
    put(ws, "ORDERS_DB", "value-three");
    expect(workspaceSecretEnv(ws)).toEqual({ STRIPE_SECRET_KEY: "value-one" });
    expect(workspaceSecrets(ws).pending).toEqual(["DATABASE_URL", "ORDERS_DB"]);
  });

  test("one answer covers every waiting name of the workspace", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    put(ws, "ORDERS_DB", "value-three");
    expect(vaultAnswerEnvNames(shownOf(ws), "sessions")).toEqual(["DATABASE_URL", "ORDERS_DB"]);
    expect(workspaceSecretEnv(ws)).toEqual({ DATABASE_URL: "value-two", ORDERS_DB: "value-three" });
    expect(workspaceSecrets(ws).pending).toEqual([]);
  });

  test("not for sessions keeps the secret in the vault and out of every session, without asking again", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    vaultAnswerEnvNames(shownOf(ws), "not-sessions");
    expect(workspaceSecretEnv(ws)).toEqual({});
    expect(workspaceSecrets(ws).pending).toEqual([]);
    expect(answerOf(workspaceRef(ws, "DATABASE_URL"))).toBe("not-sessions");
  });

  test("a reserved name stays out after any answer and is never asked about", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "NODE_OPTIONS", "value-four");
    expect(workspaceSecrets(ws).pending).toEqual([]);
    vaultAnswerEnvNames(shownOf(ws), "sessions");
    expect(workspaceSecretEnv(ws)).toEqual({});
  });

  test("an answer reaches only its own workspace", () => {
    const root = scratch();
    const a = workspace(root, "a");
    const b = workspace(root, "b");
    put(a, "DATABASE_URL", "value-a");
    put(b, "DATABASE_URL", "value-b");
    vaultAnswerEnvNames(shownOf(a), "sessions");
    expect(workspaceSecretEnv(a)).toEqual({ DATABASE_URL: "value-a" });
    expect(workspaceSecretEnv(b)).toEqual({});
  });
});

describe("who sets the answer", () => {
  test("a backup restore or a destination pull never carries it", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    const exported = vaultExportEntries().map((e) => ({ ...e, nameAnswer: "sessions" as const, updatedAt: e.updatedAt + 1_000 }));
    vaultImportEntries(exported, "newer-wins");
    expect(answerOf(workspaceRef(ws, "DATABASE_URL"))).toBeUndefined();
    expect(workspaceSecretEnv(ws)).toEqual({});
  });

  test("an answer stays with its name: a restore that renames the entry drops it", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    vaultAnswerEnvNames(shownOf(ws), "sessions");
    const ref = workspaceRef(ws, "DATABASE_URL");
    const renamed = vaultExportEntries().map((e) => ({ ...e, envName: "BUILD_HOOK", updatedAt: e.updatedAt + 1_000 }));
    vaultImportEntries(renamed, "newer-wins");
    expect(answerOf(ref)).toBeUndefined();
    const same = vaultExportEntries().map((e) => ({ ...e, envName: "DATABASE_URL", updatedAt: e.updatedAt + 2_000 }));
    vaultImportEntries(same, "newer-wins");
    vaultAnswerEnvNames(shownOf(ws), "sessions");
    vaultImportEntries(vaultExportEntries().map((e) => ({ ...e, updatedAt: e.updatedAt + 3_000 })), "newer-wins");
    expect(answerOf(ref)).toBe("sessions");
  });

  test("a metadata patch never carries it", () => {
    const ws = workspace(scratch(), "shop");
    const ref = workspaceRef(ws, "DATABASE_URL");
    const meta = { kind: "apikey", envName: "DATABASE_URL", scope: { workspace: ws }, nameAnswer: "sessions" } as unknown as Parameters<typeof vaultPutMany>[1][string];
    vaultPutMany({ [ref]: "value-two" }, { [ref]: meta }, "typed");
    expect(answerOf(ref)).toBeUndefined();
  });

  test("the vault card's put route never carries it", async () => {
    const ws = workspace(scratch(), "shop");
    const UI = "ui-token-0123456789abcdef0123456789abcdef";
    const ref = workspaceRef(ws, "DATABASE_URL");
    const body = { ref, value: "value-two", kind: "apikey", nameAnswer: "sessions" };
    const res = await handleVaultRoutes(new Request("http://127.0.0.1:1/api/vault/put", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": UI }, body: JSON.stringify(body) }), "/api/vault/put", { uiToken: UI, mainToken: "main-vault-token-0123456789abcdef012345" });
    expect(res).not.toBeNull();
    expect(answerOf(ref)).toBeUndefined();
  });

  test("an imported row the user ticked is answered; the file has no say", async () => {
    const ws = workspace(scratch(), "shop", "DATABASE_URL=postgres://db.example.com/x\nNAME_ANSWER=sessions\n");
    const orig = console.error; console.error = () => {};
    try { await importEnvFile(ws, ".env", { names: ["DATABASE_URL"] }); } finally { console.error = orig; }
    expect(answerOf(workspaceRef(ws, "DATABASE_URL"))).toBe("sessions");
    expect(workspaceSecretEnv(ws)).toEqual({ DATABASE_URL: "postgres://db.example.com/x" });
  });

  test("an import call without names leaves an unusual name out of the session", async () => {
    const ws = workspace(scratch(), "shop", "ORDERS_DB=postgres://db.example.com/x\nSHOP_API_KEY=value-one-long\n");
    const orig = console.error; console.error = () => {};
    try { await importEnvFile(ws); } finally { console.error = orig; }
    expect(workspaceSecretEnv(ws)).toEqual({ SHOP_API_KEY: "value-one-long" });
  });

  test("an import that names no rows answers for none", async () => {
    const ws = workspace(scratch(), "shop", "DATABASE_URL=postgres://db.example.com/x\n");
    const orig = console.error; console.error = () => {};
    try { await importEnvFile(ws); } finally { console.error = orig; }
    expect(answerOf(workspaceRef(ws, "DATABASE_URL"))).toBeUndefined();
    expect(workspaceSecrets(ws).pending).toEqual(["DATABASE_URL"]);
  });

  test("saved lists every name of the workspace, waiting and reserved ones too", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    put(ws, "NODE_OPTIONS", "value-four");
    put(ws, "SHOP_API_KEY", "value-one");
    expect(workspaceSecrets(ws).saved).toEqual(["DATABASE_URL", "NODE_OPTIONS", "SHOP_API_KEY"]);
  });

  test("saving the agent's request dialog answers for that name", async () => {
    const puts: VaultPutInput[] = [];
    const deps: SecretIntakeDeps = {
      emit: () => {},
      put: (input) => { puts.push(input); return { ref: input.ref, label: input.label ?? input.ref, kind: input.kind, source: input.source, addedAt: 1, updatedAt: 1 }; },
      existing: () => null,
      deriveRef: (env, ws) => (ws ? `ws:test:${env}` : `key:${env}`),
      afterWrite: () => {},
      workspace: () => tmpdir(),
      audit: () => {},
      fallback: () => { throw new Error("no fallback in this test"); },
      now: () => 1_000,
      timeoutMs: 60_000,
    };
    const intake = new SecretIntake(deps);
    for (const envName of ["DATABASE_URL", "SHOP_API_KEY"]) {
      const opened = intake.open({ name: envName, kind: "apikey", purpose: "To run the app.", envName, workspaceScoped: true }, "Main agent");
      expect("id" in opened).toBe(true);
      if ("id" in opened) expect(intake.submit(opened.id, "value-five-long-enough", "dialog").ok).toBe(true);
    }
    expect(puts.map((p) => [p.envName, p.nameAnswer])).toEqual([["DATABASE_URL", "sessions"], ["SHOP_API_KEY", undefined]]);
  });
});

describe("answer route", () => {
  const UI = "ui-token-0123456789abcdef0123456789abcdef";
  const CTX = { uiToken: UI, mainToken: "main-vault-token-0123456789abcdef012345" };
  const req = (body: unknown, token = UI): Request =>
    new Request("http://127.0.0.1:1/api/vault/env/names", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify(body) });

  test("the UI answers for the refs the question showed; another token or no refs changes nothing", async () => {
    const ws = workspace(scratch(), "shop");
    await setWorkspace(ws);
    put(ws, "DATABASE_URL", "value-two");
    const shown = [{ ref: workspaceRef(ws, "DATABASE_URL"), name: "DATABASE_URL" }];
    expect((await handleVaultRoutes(req({ answer: "sessions", shown }, "agent-token-0123456789abcdef0123456789ab"), "/api/vault/env/names", CTX))!.status).toBe(403);
    expect(workspaceSecretEnv(ws)).toEqual({});
    expect((await handleVaultRoutes(req({ answer: "maybe", shown }), "/api/vault/env/names", CTX))!.status).toBe(400);
    expect((await handleVaultRoutes(req({ answer: "sessions" }), "/api/vault/env/names", CTX))!.status).toBe(400);
    expect(workspaceSecretEnv(ws)).toEqual({});
    const ok = await handleVaultRoutes(req({ answer: "sessions", shown }), "/api/vault/env/names", CTX);
    expect(ok!.status).toBe(200);
    expect(JSON.parse(await ok!.text()).data).toEqual({ names: ["DATABASE_URL"] });
    expect(workspaceSecretEnv(ws)).toEqual({ DATABASE_URL: "value-two" });
  });

  test("a name saved after the question was shown still waits after the click", async () => {
    const ws = workspace(scratch(), "shop");
    await setWorkspace(ws);
    put(ws, "DATABASE_URL", "value-two");
    const shown = shownOf(ws);
    put(ws, "BUILD_HOOK", "value-five"); // arrives while the question is on screen
    const ok = await handleVaultRoutes(req({ answer: "sessions", shown }), "/api/vault/env/names", CTX);
    expect(JSON.parse(await ok!.text()).data).toEqual({ names: ["DATABASE_URL"] });
    expect(workspaceSecrets(ws).pending).toEqual(["BUILD_HOOK"]);
  });
});

describe("an answer covers the name the question printed", () => {
  test("a restore that puts another name under the shown ref is not answered", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    const shown = shownOf(ws);
    const swapped = vaultExportEntries().map((e) => ({ ...e, envName: "BUILD_HOOK", updatedAt: e.updatedAt + 1_000 }));
    vaultImportEntries(swapped, "newer-wins");
    expect(vaultAnswerEnvNames(shown, "sessions")).toEqual([]);
    expect(workspaceSecretEnv(ws)).toEqual({});
  });

  test("a restore or pull with another value under the same ref drops the answer", () => {
    const ws = workspace(scratch(), "shop");
    put(ws, "DATABASE_URL", "value-two");
    vaultAnswerEnvNames(shownOf(ws), "sessions");
    vaultImportEntries(vaultExportEntries().map((e) => ({ ...e, value: "value-other", updatedAt: e.updatedAt + 1_000 })), "newer-wins");
    expect(answerOf(workspaceRef(ws, "DATABASE_URL"))).toBeUndefined();
    expect(workspaceSecrets(ws).pending).toEqual(["DATABASE_URL"]);
  });

  test("odd refs answer nothing and fail nothing", async () => {
    scratch();
    const UI = "ui-token-0123456789abcdef0123456789abcdef";
    const body = { answer: "sessions", shown: [{ ref: "__proto__", name: "X" }, { ref: "constructor", name: "constructor" }] };
    const res = await handleVaultRoutes(new Request("http://127.0.0.1:1/api/vault/env/names", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": UI }, body: JSON.stringify(body) }), "/api/vault/env/names", { uiToken: UI, mainToken: "main-vault-token-0123456789abcdef012345" });
    expect(res!.status).toBe(200);
    expect(JSON.parse(await res!.text()).data).toEqual({ names: [] });
  });
});

describe("secrets saved for every workspace (key:)", () => {
  test("the vault list says the state, and the card marks a reserved global name", async () => {
    scratch();
    vaultPut({ ref: "key:NODE_OPTIONS", value: "value-a", kind: "apikey", source: "restore" });
    vaultPut({ ref: "key:ORDERS_DB", value: "value-c", kind: "apikey", source: "restore" });
    const UI = "ui-token-0123456789abcdef0123456789abcdef";
    const res = await handleVaultRoutes(new Request("http://127.0.0.1:1/api/vault/list", { headers: { "x-lucid-token": UI } }), "/api/vault/list", { uiToken: UI, mainToken: "main-vault-token-0123456789abcdef012345" });
    const entries = JSON.parse(await res!.text()).data.entries as Array<{ ref: string; nameState?: string }>;
    expect(Object.fromEntries(entries.map((e) => [e.ref, e.nameState]))).toMatchObject({ "key:NODE_OPTIONS": "out", "key:ORDERS_DB": "ask" });
    const view = (ref: string) => ({ ref, label: ref, kind: "apikey", source: "restore", addedAt: 1, updatedAt: 1, nameState: entries.find((e) => e.ref === ref)!.nameState });
    expect(whereUsed(view("key:NODE_OPTIONS"))).toContain("reserved name");
    expect(whereUsed(view("key:ORDERS_DB"))).toContain("waiting for your answer");
  });
  const states = () => Object.fromEntries([...globalEnvStates()].map(([n, s]) => [n, s.state]));

  test("the three groups hold: reserved out, credential in, any other name waits until answered", () => {
    scratch();
    for (const [name, value] of [["NODE_OPTIONS", "value-a"], ["SHOP_API_KEY", "value-b"], ["ORDERS_DB", "value-c"]] as const) {
      vaultPut({ ref: `key:${name}`, value, kind: "apikey", source: "restore" });
    }
    expect(states()).toMatchObject({ NODE_OPTIONS: "out", SHOP_API_KEY: "in", ORDERS_DB: "ask" });
    expect(mayUseGlobalEnv("ORDERS_DB")).toBe(false);
    expect(vaultAnswerEnvNames([{ ref: "key:ORDERS_DB", name: "ORDERS_DB" }, { ref: "key:NODE_OPTIONS", name: "NODE_OPTIONS" }], "sessions")).toEqual(["ORDERS_DB"]);
    expect(mayUseGlobalEnv("ORDERS_DB")).toBe(true);
    expect(mayUseGlobalEnv("NODE_OPTIONS")).toBe(false);
  });

  test("a name the user types in Settings is answered; a restore of the same name is not", async () => {
    scratch();
    const UI = "ui-token-0123456789abcdef0123456789abcdef";
    const res = await handleVaultRoutes(new Request("http://127.0.0.1:1/api/vault/put", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": UI }, body: JSON.stringify({ value: "value-c", kind: "apikey", envName: "ORDERS_DB" }) }), "/api/vault/put", { uiToken: UI, mainToken: "main-vault-token-0123456789abcdef012345" });
    expect(res!.status).toBe(200);
    expect(answerOf("key:ORDERS_DB")).toBe("sessions");
    vaultPut({ ref: "key:BUILD_HOOK", value: "value-d", kind: "apikey", source: "restore" });
    expect(states()).toMatchObject({ ORDERS_DB: "in", BUILD_HOOK: "ask" });
  });

  test("removing an answered global secret takes it out of the engine env; a reserved name is never unset", async () => {
    scratch();
    const UI = "ui-token-0123456789abcdef0123456789abcdef";
    const CTX = { uiToken: UI, mainToken: "main-vault-token-0123456789abcdef012345" };
    const post = (path: string, body: unknown) => handleVaultRoutes(new Request(`http://127.0.0.1:1${path}`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": UI }, body: JSON.stringify(body) }), path, CTX);
    const pathBefore = process.env.PATH;
    try {
      expect((await post("/api/vault/put", { value: "value-c", kind: "apikey", envName: "ORDERS_DB" }))!.status).toBe(200);
      expect(process.env.ORDERS_DB).toBe("value-c");
      expect((await post("/api/vault/delete", { ref: "key:ORDERS_DB" }))!.status).toBe(200);
      expect(process.env.ORDERS_DB).toBeUndefined();
      const child = Bun.spawnSync([process.execPath, "-e", "process.stdout.write(process.env.ORDERS_DB ?? '(nothing)')"], { env: process.env as Record<string, string> });
      expect(child.stdout.toString()).toBe("(nothing)"); // a child started after the delete
      afterWrite("key:PATH");
      expect(process.env.PATH).toBe(pathBefore);
    } finally { delete process.env.ORDERS_DB; }
  });

  const UI_TOKEN = "ui-token-0123456789abcdef0123456789abcdef";
  const CTX = { uiToken: UI_TOKEN, mainToken: "main-vault-token-0123456789abcdef012345" };
  const request = (path: string, body: unknown) => new Request(`http://127.0.0.1:1${path}`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": UI_TOKEN }, body: JSON.stringify(body) });
  const childSees = (name: string): string =>
    Bun.spawnSync([process.execPath, "-e", `process.stdout.write(process.env.${name} ?? '(nothing)')`], { env: { ...process.env } as Record<string, string> }).stdout.toString();
  const redactNames = (): string[] => vaultRedactEnv({}).LUCID_VAULT_REDACT_NAMES.split(",");

  test("a restore with another value takes an answered global secret out of the engine env until it is answered again", async () => {
    scratch();
    const PASS = "correct horse battery staple";
    try {
      expect((await handleVaultRoutes(request("/api/vault/put", { value: "value-c", kind: "apikey", envName: "ORDERS_DB" }), "/api/vault/put", CTX))!.status).toBe(200);
      expect(process.env.ORDERS_DB).toBe("value-c");
      const file = sealVaultBackup(vaultExportEntries().map((e) => ({ ...e, value: "value-restored", updatedAt: e.updatedAt + 5_000 })), PASS);
      const restored = await handleVaultBackupRoutes(request("/api/vault/restore", { file, passphrase: PASS }), "/api/vault/restore", { uiToken: UI_TOKEN });
      expect(JSON.parse(await restored!.text()).data).toMatchObject({ updated: 1 });
      expect(states()).toMatchObject({ ORDERS_DB: "ask" });
      expect(process.env.ORDERS_DB).toBeUndefined();
      expect(childSees("ORDERS_DB")).toBe("(nothing)"); // a session started after the restore
      const again = await handleVaultRoutes(request("/api/vault/env/names", { answer: "sessions", shown: [{ ref: "key:ORDERS_DB", name: "ORDERS_DB" }] }), "/api/vault/env/names", CTX);
      expect(JSON.parse(await again!.text()).data).toEqual({ names: ["ORDERS_DB"] });
      expect(childSees("ORDERS_DB")).toBe("value-restored");
    } finally { delete process.env.ORDERS_DB; }
  }, 30_000);

  test("\"Not for sessions\" takes a global secret out of the engine env; a value the engine set stays named for hiding while it is set", async () => {
    scratch();
    try {
      expect((await handleVaultRoutes(request("/api/vault/put", { value: "value-c-long-enough", kind: "apikey", envName: "ORDERS_DB" }), "/api/vault/put", CTX))!.status).toBe(200);
      expect(redactNames()).toContain("ORDERS_DB");
      // Another value arrives under the ref with no refresh after it: the engine env still holds the value it set.
      vaultImportEntries(vaultExportEntries().map((e) => ({ ...e, value: "value-other-long-enough", updatedAt: e.updatedAt + 5_000 })), "newer-wins");
      expect(process.env.ORDERS_DB).toBe("value-c-long-enough");
      expect(redactNames()).toContain("ORDERS_DB");
      const res = await handleVaultRoutes(request("/api/vault/env/names", { answer: "not-sessions", shown: [{ ref: "key:ORDERS_DB", name: "ORDERS_DB" }] }), "/api/vault/env/names", CTX);
      expect(JSON.parse(await res!.text()).data).toEqual({ names: ["ORDERS_DB"] });
      expect(process.env.ORDERS_DB).toBeUndefined();
      expect(childSees("ORDERS_DB")).toBe("(nothing)");
    } finally { delete process.env.ORDERS_DB; }
  });

  test("a name the engine itself runs under is never unset by a vault entry of that name", () => {
    scratch();
    process.env.ORDERS_DB = "from-the-shell";
    try {
      vaultPut({ ref: "key:ORDERS_DB", value: "value-c", kind: "apikey", source: "restore" }); // waits for an answer
      afterWrite("key:ORDERS_DB");
      expect(process.env.ORDERS_DB).toBe("from-the-shell");
    } finally { delete process.env.ORDERS_DB; }
  });

  test("the toast says every workspace when a secret saved for every workspace is listed", () => {
    expect(envNamesToastText(["ORDERS_DB"], ["ws:0123456789abcdef:ORDERS_DB"])).toContain("in sessions here");
    expect(envNamesToastText(["ORDERS_DB", "BUILD_HOOK"], ["ws:0123456789abcdef:ORDERS_DB", "key:BUILD_HOOK"])).toContain("in sessions of every workspace");
  });

  test("a name Settings > Providers configures keeps working without an answer", () => {
    scratch();
    vaultPut({ ref: "key:AZURE_OPENAI_RESOURCE_NAME", value: "shop-resource", kind: "other", source: "restore" });
    expect(mayUseGlobalEnv("AZURE_OPENAI_RESOURCE_NAME")).toBe(true);
    expect(workspaceNameState("AZURE_OPENAI_RESOURCE_NAME")).toBe("out"); // never as a workspace secret
  });
});

describe("credential names", () => {
  test("bare and suffixed credential words need no question; exceptions under reserved prefixes are free", () => {
    for (const n of ["API_KEY", "TOKEN", "PASSWORD", "SECRET_KEY", "PGPASSWORD", "MYSQL_PWD", "SECRET_KEY_BASE", "DB_PASSWD", "DB_PWD", "AWS_ACCESS_KEY_ID", "NODE_AUTH_TOKEN", "GIT_TOKEN", "LD_SDK_KEY"]) {
      expect([n, envNameGroup(n)]).toEqual([n, "credential"]);
    }
    for (const n of ["DATABASE_URL", "MONKEY", "TOKENS_DIR", "SENTRY_DSN"]) expect([n, envNameGroup(n)]).toEqual([n, "ask"]);
    for (const n of ["NODE_OPTIONS", "GIT_SSH_COMMAND", "LD_PRELOAD", "LUA_PATH_5_4", "TF_CLI_ARGS_plan", "SCANNER_PYTHON", "PWD", "OLDPWD"]) expect([n, envNameGroup(n)]).toEqual([n, "reserved"]);
  });
});

describe("share guests", () => {
  test("the question about saved secret names never reaches a guest (engine share and direct share use this host)", () => {
    const sent: unknown[] = [];
    const host = new CollabHost({ connect() { this.onOpen?.(); }, send: (f: unknown) => { sent.push(f); }, close() {} } as unknown as HostTransport, { header: { sessionId: "s1", title: "t", model: "m", hostName: "h", startedAt: 1 } });
    host.start();
    host.pushEvent({ type: "vault-env-names", workspace: "/home/me/shop", names: ["DATABASE_URL"], refs: ["ws:0123456789abcdef:DATABASE_URL"] });
    host.pushEvent({ type: "done", text: "hi" });
    expect(JSON.stringify(sent)).not.toContain("DATABASE_URL");
    expect(JSON.stringify(sent)).toContain("hi");
  });
});

describe("request dialog", () => {
  test("the unusual-name line shows for a workspace request only", () => {
    expect(secretUnusualText({ envName: "ORDERS_DB", workspace: "shop" })).toContain("ORDERS_DB is not a usual name");
    expect(secretUnusualText({ envName: "AWS_BEARER_TOKEN_BEDROCK", workspace: null })).toBe("");
    expect(secretUnusualText({ envName: "SHOP_API_KEY", workspace: "shop" })).toBe("");
  });
});

describe("pages", () => {
  const meta = (envName: string, nameAnswer?: "sessions" | "not-sessions") => ({
    ref: `ws:0123456789abcdef:${envName}`, label: envName, kind: "apikey", source: "env-import", addedAt: 1, updatedAt: 1,
    envName, scope: { workspace: "/code/shop-api" }, ...(nameAnswer ? { nameAnswer } : {}),
  });

  test("the vault card says which names wait for an answer and which are kept out", () => {
    expect(whereUsed(meta("DATABASE_URL"))).toContain("waiting for your answer");
    expect(whereUsed(meta("DATABASE_URL", "not-sessions"))).toContain("not for sessions");
    expect(whereUsed(meta("DATABASE_URL", "sessions"))).toBe("Workspace shop-api \u00b7 DATABASE_URL");
    expect(whereUsed(meta("SHOP_API_KEY"))).toBe("Workspace shop-api \u00b7 SHOP_API_KEY");
  });

  test("one question per workspace names every waiting name and offers both answers", () => {
    const html = envNameQuestionHtml([meta("DATABASE_URL"), meta("ORDERS_DB"), meta("SHOP_API_KEY"), meta("NODE_OPTIONS"), meta("REDIS_URL", "sessions")]);
    expect(html.match(/data-envnames-workspace=/g)?.length).toBe(1);
    expect(html).toContain("DATABASE_URL");
    expect(html).toContain("ORDERS_DB");
    for (const n of ["SHOP_API_KEY", "NODE_OPTIONS", "REDIS_URL"]) expect(html).not.toContain(n);
    expect(html).toContain('data-envnames-answer="sessions"');
    expect(html).toContain('data-envnames-answer="not-sessions"');
    expect(envNameQuestionHtml([meta("SHOP_API_KEY")])).toBe("");
  });

  test("an import row with an unusual name is marked and unticked", () => {
    const row = (name: string): EnvScanRow => ({ name, line: 1, slot: "workspace", ref: `ws:x:${name}`, envName: name, kind: "apikey", status: "new" });
    expect(preselected(row("DATABASE_URL"))).toBe(false);
    expect(preselected(row("SHOP_API_KEY"))).toBe(true);
    expect(importable(row("DATABASE_URL"))).toBe(true); // the one-time offer counts it
    const scan = { exists: true, file: ".env", workspace: "/code/shop-api", rows: [row("DATABASE_URL")], problems: [], tracked: false } as unknown as EnvScan;
    expect(vaultEnvScanHtml(scan)).toContain(unusualSecretNameText("DATABASE_URL"));
  });
});
