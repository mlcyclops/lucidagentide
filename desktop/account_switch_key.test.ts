// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-ACCT.1 (ADR-0375): a key saved in the provider's own field is one of its accounts. Switching to another
// account writes over that field's slot, so the key is kept as a stored account first. These run the steps of
// /api/accounts/switch for a key account: keepSlotKey, then setKey.

import { afterAll, afterEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { deriveAccounts, LEGACY_KEY_ACCOUNT_ID } from "./account_policy.ts";
import { _setVaultBackendForTest, type OsKeyStore } from "./engine_vault.ts";
import { addKeyAccount, keepSlotKey, load, providerAccounts, removeAccount, setKey } from "./settings_store.ts";

const ENVS = ["LUCID_VAULT_TEST_KEY", "LUCID_VAULT_TEST_KEY_2"] as const;
const ENV_BEFORE = Object.fromEntries(["LUCID_GUI_SETTINGS_FILE", "LUCID_ENGINE_VAULT_DIR", ...ENVS].map((k) => [k, process.env[k]]));
const dirs: string[] = [];

function scratch(): void {
  const dir = mkdtempSync(join(tmpdir(), "lucid-acct-"));
  dirs.push(dir);
  process.env.LUCID_GUI_SETTINGS_FILE = join(dir, "lucid-gui.json");
  delete process.env.LUCID_ENGINE_VAULT_DIR;
}
function store(working: () => boolean = () => true): void {
  let held: Buffer | null = null;
  const s: OsKeyStore = {
    kind: "dpapi",
    read: () => (held && working() ? Buffer.from(held) : { missing: held ? "unreadable" : "absent" }) as ReturnType<OsKeyStore["read"]>,
    create: (k) => { held = Buffer.from(k); return true; },
  };
  _setVaultBackendForTest(() => s);
}
afterEach(() => _setVaultBackendForTest(null));
afterAll(() => {
  for (const [k, v] of Object.entries(ENV_BEFORE)) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const slot = (env: string): string | undefined => load().keys?.[env];
const listed = (provider: string, env: string) =>
  deriveAccounts({ oauthRows: [], stored: providerAccounts(provider), legacyKey: slot(env) }).map((a) => [a.name, a.keyLast4]);
/** The route's two steps for a key account. */
function switchTo(provider: string, env: string, id: string): void {
  const key = providerAccounts(provider).find((a) => a.id === id)!.key!;
  keepSlotKey(provider, env, key);
  setKey(env, key);
}

describe("switching to a stored key account", () => {
  test("keeps the field's key as an account, and the way back restores it", () => {
    scratch(); store();
    setKey(ENVS[0], "sk-test-first-0001");
    const work = addKeyAccount("xai", "Work", "sk-test-work-0002")!;
    expect(listed("xai", ENVS[0])).toEqual([["Work", "0002"], ["API key", "0001"]]);
    switchTo("xai", ENVS[0], work.id);
    expect(listed("xai", ENVS[0])).toEqual([["Work", "0002"], ["API key", "0001"]]);
    const first = providerAccounts("xai").find((a) => a.name === "API key")!;
    switchTo("xai", ENVS[0], first.id);
    expect(slot(ENVS[0])).toBe("sk-test-first-0001");
    expect(listed("xai", ENVS[0])).toEqual([["Work", "0002"], ["API key", "0001"]]);
  });

  test("keeps each provider's own key, and stores no key twice", () => {
    scratch(); store();
    setKey(ENVS[0], "sk-test-first-0001");
    setKey(ENVS[1], "sk-test-other-0003");
    const a = addKeyAccount("xai", "Work", "sk-test-work-0002")!;
    const b = addKeyAccount("openai", "Spare", "sk-test-spare-0004")!;
    switchTo("xai", ENVS[0], a.id);
    switchTo("openai", ENVS[1], b.id);
    switchTo("xai", ENVS[0], a.id);
    expect(providerAccounts("xai").map((x) => x.name)).toEqual(["Work", "API key"]);
    expect(providerAccounts("openai").map((x) => x.name)).toEqual(["Spare", "API key"]);
  });

  test("keeps a key typed over an older one, and removing the kept one leaves the slot", () => {
    scratch(); store();
    setKey(ENVS[0], "sk-test-old-0001");
    const work = addKeyAccount("xai", "Work", "sk-test-work-0002")!;
    setKey(ENVS[0], "sk-test-new-0005"); // the field replaces its own key
    switchTo("xai", ENVS[0], work.id);
    const kept = providerAccounts("xai").find((a) => a.name === "API key")!;
    expect(kept.key).toBe("sk-test-new-0005");
    removeAccount("xai", kept.id);
    expect(slot(ENVS[0])).toBe("sk-test-work-0002");
    expect(listed("xai", ENVS[0]).map((a) => a[0])).toEqual(["Work"]);
    expect(providerAccounts("xai").some((a) => a.id === LEGACY_KEY_ACCOUNT_ID)).toBe(false);
  });

  test("a key store that cannot take the key stops the switch before the slot changes", () => {
    scratch();
    let working = true;
    store(() => working);
    setKey(ENVS[0], "sk-test-first-0001");
    const work = addKeyAccount("xai", "Work", "sk-test-work-0002")!;
    working = false;
    const orig = console.error; console.error = () => {};
    try {
      expect(() => switchTo("xai", ENVS[0], work.id)).toThrow();
    } finally { console.error = orig; }
    working = true;
    expect(slot(ENVS[0])).toBe("sk-test-first-0001");
  });
});
