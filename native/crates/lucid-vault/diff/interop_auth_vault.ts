// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The Bun side of tests/auth_vault_bun.rs: one vault file shared with the Rust adapter, as omp (Bun) and LUCID share
// agent.db. Reads and switches go through desktop/auth_vault.ts. Fake tokens only, and only the path it is given.
// Usage: bun interop_auth_vault.ts seed|read|switch|hold <db> [identity]

import { Database } from "bun:sqlite";
import * as vault from "../../../../desktop/auth_vault.ts";

const [mode, path, identity] = process.argv.slice(2);
if (!mode || !path) throw new Error("usage: seed|read|switch|hold <db> [identity]");
const P = "openai-codex";

if (mode === "seed") {
  const db = new Database(path);
  db.exec("PRAGMA journal_mode = WAL");
  // omp's table and indexes.
  db.exec(`create table auth_credentials (id integer primary key autoincrement, provider text not null,
    credential_type text not null, data text not null, salt text default null, disabled_cause text default null,
    identity_key text default null, created_at integer not null default 0, updated_at integer not null default 0);
    create index idx_auth_provider on auth_credentials(provider);
    create index idx_auth_provider_identity on auth_credentials(provider, identity_key) where identity_key is not null;
    create table auth_change_revision (id integer primary key check (id = 1), revision integer not null);
    insert into auth_change_revision (id, revision) values (1, 0);`);
  for (const op of ["insert", "update", "delete"]) {
    db.exec(`create trigger auth_change_revision_auth_credentials_${op} after ${op} on auth_credentials
      begin update auth_change_revision set revision = revision + 1 where id = 1; end;`);
  }
  const insert = db.query("insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key, updated_at) values (?,?,?,?,?,?)");
  insert.run(P, "oauth", "TOKEN-A", null, "email:a@example.com", 1_700_000_000);
  insert.run(P, "oauth", "TOKEN-B", null, "email:b@example.com", 1_700_000_005);
  insert.run(P, "oauth", "TOKEN-C", "lucid:inactive-account", "email:c@example.com", 1_700_000_001);
  insert.run(P, "api_key", "sk-fake", null, null, 1_700_000_002);
  db.close();
} else if (mode === "read") {
  // Read-write, and open until the output is printed: the Mac's system SQLite cannot open a WAL database
  // read-only without its -shm file, and the vault functions below open it read-only.
  const db = new Database(path);
  const rows = db.query("select id, credential_type, identity_key, disabled_cause from auth_credentials where provider = ? order by id").all(P);
  const snapshot = vault.credentialSnapshot(P, path).map((r) => ({ id: r.id, identityKey: r.identityKey, updatedAt: r.updatedAt, active: r.active }));
  console.log(JSON.stringify({ rows, list: vault.listOauthRows(P, path), snapshot }));
  db.close();
} else if (mode === "switch") {
  console.log(JSON.stringify(vault.activateOauthIdentity(P, identity ?? null, path)));
} else if (mode === "hold") {
  // Holds the write lock with an uncommitted change until stdin closes.
  const db = new Database(path);
  db.exec("BEGIN IMMEDIATE");
  db.query("update auth_credentials set disabled_cause = 'held' where identity_key = ?").run(identity ?? "");
  console.log("held");
  await Bun.stdin.text();
  db.exec("COMMIT");
  db.close();
} else {
  throw new Error(`unknown mode ${mode}`);
}
