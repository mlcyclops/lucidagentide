// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/market_auth_store.ts over the real TS engine vault: a temp settings file and
// an in-memory OS key store, so no real vault or key store is touched. Fake secrets only.

import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { _setVaultBackendForTest, type OsKeyStore } from "../../../../desktop/engine_vault.ts";
import { MARKET_AUTH_REF, MARKET_RECEIPTS_REF, readMarketAuth, readReceipts, renewMarketAuth, writeReceipts } from "../../../../desktop/market_auth_store.ts";
import { vaultGet, vaultPut } from "../../../../desktop/vault_store.ts";
import type { Add } from "./gen.ts";

const ENV = ["LUCID_GUI_SETTINGS_FILE", "LUCID_ENGINE_VAULT_DIR", "LUCID_OMP_MODELS_YAML"] as const;

/** Runs `fn` against a fresh, empty vault and removes it afterwards. */
async function inVault<T>(fn: () => T | Promise<T>): Promise<T> {
  const before = ENV.map((k) => process.env[k]);
  const root = mkdtempSync(join(tmpdir(), "lucid-diff-market-"));
  process.env.LUCID_GUI_SETTINGS_FILE = join(root, "lucid-gui.json");
  process.env.LUCID_OMP_MODELS_YAML = join(root, "models.yml");
  delete process.env.LUCID_ENGINE_VAULT_DIR;
  let held: Buffer | null = randomBytes(32);
  const store: OsKeyStore = { kind: "dpapi", read: () => (held ? Buffer.from(held) : { missing: "absent" }), create: (k: Buffer) => { held = Buffer.from(k); return true; } };
  _setVaultBackendForTest(() => store);
  try {
    return await fn();
  } finally {
    _setVaultBackendForTest(null);
    ENV.forEach((k, i) => { if (before[i] === undefined) delete process.env[k]; else process.env[k] = before[i]; });
    rmSync(root, { recursive: true, force: true });
  }
}

const seed = (ref: string, value: string | null): void => {
  if (value) vaultPut({ ref, value, kind: "json", source: "typed" });
};

const NOW = 1_800_000_000_000;

export default function marketAuthStoreCases(add: Add): void {
  const records: Array<string | null> = [
    null, "not json", "[]", "null", "3", "{}", "{\"idToken\":\"\",\"expiresAt\":1}", "{\"idToken\":\"i\",\"expiresAt\":0}", "{\"idToken\":\"i\",\"expiresAt\":5}",
    "{\"idToken\":\"i\",\"expiresAt\":1.8e12,\"email\":\"a@x.test\",\"refreshToken\":\"fake-r\",\"extra\":1}", "{\"idToken\":\"i\",\"expiresAt\":5,\"email\":\"\"}",
    "{\"idToken\":\"i\",\"expiresAt\":5,\"driveToken\":\"fake-d\",\"driveExpiresAt\":9}", "{\"idToken\":\"i\",\"expiresAt\":5,\"driveToken\":\"fake-d\"}",
  ];
  records.forEach((raw, i) => add("market_auth_read", `${i}`, raw, (v) => inVault(() => { seed(MARKET_AUTH_REF, v); return readMarketAuth(); })));

  type Patch = { set?: Record<string, unknown>; drop?: unknown[] };
  const many = Object.fromEntries(Array.from({ length: 503 }, (_, i) => [`w${i}`, (i % 7) + 1]));
  const receipts: Array<{ raw: string | null; patches: Patch[] }> = [
    { raw: null, patches: [] }, { raw: null, patches: [{}] }, { raw: "not json", patches: [{ set: { a: 1 } }] }, { raw: "[1]", patches: [{ set: { a: 1 } }] },
    { raw: "{\"a\":5,\"B\":5,\"c\":0,\"d\":-1,\"e\":\"5\",\"f\":null,\"g\":1.5,\"h\":1e21,\"-i\":2,\"__proto__\":3}", patches: [] },
    { raw: "{\"a\":5}", patches: [{ set: { a: 4, b: 2 } }] }, { raw: "{\"a\":5}", patches: [{ set: { a: 6 } }] }, { raw: "{\"a\":5}", patches: [{ set: { a: 5 } }] },
    { raw: "{\"a\":5}", patches: [{ drop: ["a"] }] }, { raw: "{\"a\":5,\"b\":6}", patches: [{ drop: ["a", 7, null, "zz"] }] }, { raw: null, patches: [{ drop: ["a"] }] },
    { raw: null, patches: [{ set: { ["a".repeat(100)]: 2, ["a".repeat(101)]: 3, "": 4, "A": 5, "_a": 6, ".a": 7, "a/b": 8, "a b": 9, "0.-_": 10 } }] },
    { raw: null, patches: [{ set: { a: 1e300, b: 9007199254740993, c: 0.1 } }, { set: { d: NOW }, drop: ["a"] }] },
    { raw: null, patches: [{ set: many }] },
  ];
  receipts.forEach((c, i) => add("market_receipts", `${i}`, c, (v) => inVault(() => {
    seed(MARKET_RECEIPTS_REF, v.raw);
    const counts = v.patches.map((p) => writeReceipts(p));
    return { counts, held: readReceipts(), stored: vaultGet(MARKET_RECEIPTS_REF) !== undefined };
  })));

  type Fetch = { status: number; body: string } | { throw: true };
  const rec = { idToken: "fake-old-id", expiresAt: NOW - 1000, email: "a@x.test", refreshToken: "fake-refresh" };
  const fetches: Fetch[] = [
    { throw: true }, { status: 200, body: "{\"id_token\":\"fake-new-id\",\"expires_in\":\"60\"}" },
    { status: 200, body: "{\"id_token\":\"fake-new-id\",\"refresh_token\":\"fake-rolled\",\"expires_in\":3600}" }, { status: 200, body: "nope" },
    { status: 400, body: "{\"error\":{\"message\":\"INVALID_REFRESH_TOKEN\"}}" }, { status: 400, body: "{\"error\":{\"message\":\"OTHER\"}}" }, { status: 503, body: "" },
  ];
  const records2 = [null, rec, { ...rec, expiresAt: NOW + 3_600_000 }, { idToken: "fake-id", expiresAt: NOW - 1 }, { idToken: "fake-id", expiresAt: NOW + 1 }];
  let n = 0;
  for (const held of records2) for (const fetch of fetches) {
    add("market_auth_renew", `${n++}`, { rec: held, fetch, now: NOW }, (v) => inVault(async () => {
      seed(MARKET_AUTH_REF, v.rec ? JSON.stringify(v.rec) : null);
      const fetchImpl = (async () => {
        if ("throw" in v.fetch) throw new Error("offline");
        return new Response(v.fetch.body, { status: v.fetch.status });
      }) as unknown as typeof globalThis.fetch;
      const reply = await renewMarketAuth({ apiKey: "fake-key", fetchImpl, now: v.now });
      return { reply, held: readMarketAuth() };
    }));
  }
}
