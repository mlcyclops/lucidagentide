// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/auth_vault.ts against a real SQLite file: each case seeds `auth_credentials` with a
// generated row set (fake blobs only), runs the TypeScript, and records the result plus every row's final cause. The
// Rust port replays the same rows through an in-memory AuthStore, so the SQL predicates are what is compared.
// gen.ts calls the default export with its `add`. The row sets come from a fixed-seed generator.

import { Database } from "bun:sqlite";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as vault from "../../../../desktop/auth_vault.ts";
import type { Add } from "./gen.ts";

type Row = { provider: string; type: string; identity: string | null; cause: string | null; updatedAt: number; data: string };
type Case = { rows: Row[]; provider: string; identity: string | null; activeIds: Record<string, string> };

let seed = 7;
const pick = <T>(from: readonly T[]): T => {
  seed = (seed * 48271) % 2147483647;
  return from[seed % from.length]!;
};

function caseAt(): Case {
  const count = pick([0, 1, 2, 3, 4, 5, 6]);
  const rows: Row[] = [];
  for (let i = 0; i < count; i++) {
    rows.push({
      provider: pick(["p1", "p1", "p2"]), type: pick(["oauth", "oauth", "oauth", "api_key"]), identity: pick([null, "a", "a", "b", "c"]),
      cause: pick([null, null, null, "lucid:inactive-account", "logged out by user", ""]), updatedAt: pick([1, 2, 2, 3]), data: pick(["t1", "t2", "t3"]),
    });
  }
  const activeIds: Record<string, string> = {};
  for (const p of ["p1", "p2"]) {
    const id = pick([null, "oauth:a", "oauth:b", "oauth:unknown", "oauth:gone"]);
    if (id !== null) activeIds[p] = id;
  }
  return { rows, provider: pick(["p1", "p1", "p2", "p3", ""]), identity: pick([null, "a", "b"]), activeIds };
}

function withDb<T>(rows: Row[], run: (path: string) => T): { result: T; causes: Array<[number, string | null]> } {
  const dir = mkdtempSync(join(tmpdir(), "lucid-auth-diff-"));
  const path = join(dir, "agent.db");
  try {
    const db = new Database(path);
    db.exec("create table auth_credentials (id integer primary key autoincrement, provider text not null, credential_type text not null, data text not null, disabled_cause text, identity_key text, updated_at integer not null)");
    const insert = db.query("insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key, updated_at) values (?,?,?,?,?,?)");
    for (const r of rows) insert.run(r.provider, r.type, r.data, r.cause, r.identity, r.updatedAt);
    db.close();
    const result = run(path);
    const after = new Database(path, { readonly: true });
    const causes = (after.query("select id, disabled_cause from auth_credentials order by id").all() as { id: number; disabled_cause: string | null }[]).map((r): [number, string | null] => [r.id, r.disabled_cause]);
    after.close();
    return { result, causes };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

export default function authVaultCases(add: Add): void {
  const writes: Array<[string, (c: Case, path: string) => unknown]> = [
    ["clear_disabled_credential", (c, p) => vault.clearDisabledCredential(c.provider, p)],
    ["disconnect_credential", (c, p) => vault.disconnectCredential(c.provider, p)],
    ["clear_all_oauth_credentials", (_c, p) => vault.clearAllOauthCredentials(p)],
    ["disconnect_oauth_identity", (c, p) => vault.disconnectOauthIdentity(c.provider, c.identity, p)],
    ["list_oauth_rows", (c, p) => vault.listOauthRows(c.provider, p)],
    ["activate_oauth_identity", (c, p) => vault.activateOauthIdentity(c.provider, c.identity, p)],
    ["activate_landed_identity", (c, p) => vault.activateLandedIdentity(c.provider, c.identity, p)],
    ["park_all_oauth", (c, p) => vault.parkAllOauth(c.provider, p)],
    ["enforce_one_active_oauth", (c, p) => vault.enforceOneActiveOauth((provider) => c.activeIds[provider], p)],
  ];
  for (const [fn, run] of writes) {
    for (let i = 0; i < 60; i++) add(fn, `${i}`, caseAt(), (c) => withDb(c.rows, (path) => run(c, path)));
  }

  // landed_identity: a snapshot, a few edits, another snapshot.
  type Login = { rows: Row[]; edits: Array<{ id: number; data: string; updatedAt: number }>; added: Row[]; exitedOk: boolean };
  for (let i = 0; i < 120; i++) {
    const rows = caseAt().rows.map((r) => ({ ...r, provider: "p1", type: "oauth" }));
    const edits = rows.length ? Array.from({ length: pick([0, 1, 2]) }, () => ({ id: 1 + pick([...rows.keys()]), data: pick(["t1", "t2", "t9"]), updatedAt: pick([1, 2, 3, 4]) })) : [];
    const added = pick([true, false, false]) ? caseAt().rows.map((r) => ({ ...r, provider: "p1", type: "oauth" })).slice(0, 2) : [];
    add("landed_identity", `${i}`, { rows, edits, added, exitedOk: pick([true, false]) } as Login, (c) => withDb(c.rows, (path) => {
      const before = vault.credentialSnapshot("p1", path);
      const db = new Database(path);
      for (const e of c.edits) db.query("update auth_credentials set data = ?, updated_at = ? where id = ?").run(e.data, e.updatedAt, e.id);
      for (const r of c.added) db.query("insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key, updated_at) values (?,?,?,?,?,?)").run(r.provider, r.type, r.data, r.cause, r.identity, r.updatedAt);
      db.close();
      return vault.landedIdentity(before, vault.credentialSnapshot("p1", path), c.exitedOk) ?? null;
    }).result);
  }
}
