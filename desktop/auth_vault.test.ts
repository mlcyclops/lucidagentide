// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/auth_vault.test.ts - clearDisabledCredential only ever nulls a stale `disabled_cause`,
// never touches the token blob, and is a safe no-op on the active / missing / absent cases.
//
// The second half of the file covers credentialSnapshot / landedIdentity (ADR-0316, ADR-0831): deciding
// which identity an `auth-broker login` actually wrote, trusting the broker's exit code only for a rewrite of
// the already-active account (which omp's own token refresh also produces), so a login that succeeded always
// respawns omp and a login that failed never resurrects a logged-out row; activateLandedIdentity, which makes
// that identity the provider's one active account; and enforceOneActiveOauth, which keeps it that way.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { Database } from "bun:sqlite";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import {
  activateLandedIdentity,
  clearAllOauthCredentials,
  clearDisabledCredential,
  credentialSnapshot,
  disconnectCredential,
  enforceOneActiveOauth,
  landedIdentity,
} from "./auth_vault.ts";

let dbPath = "";
function seed(disabledCause: string | null): void {
  const db = new Database(dbPath);
  db.exec("create table auth_credentials (id integer primary key, provider text, credential_type text, data text, disabled_cause text, identity_key text)");
  db.query("insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key) values (?,?,?,?,?)")
    .run("openai-codex", "oauth", '{"access":"TOKEN-DO-NOT-TOUCH","refresh":"RT"}', disabledCause, "email:operator@example.com");
  db.close();
}
function read(provider: string): { data: string; disabled_cause: string | null } | null {
  const db = new Database(dbPath, { readonly: true });
  try { return db.query("select data, disabled_cause from auth_credentials where provider = ?").get(provider) as never; }
  finally { db.close(); }
}

beforeEach(() => { dbPath = join(tmpdir(), `lucid-vault-${process.pid}-${Math.floor(performance.now() * 1000)}.db`); });
afterEach(() => { try { rmSync(dbPath, { force: true }); } catch { /* ignore */ } });

describe("clearDisabledCredential", () => {
  test("clears a stale disabled_cause and re-enables, leaving the token blob untouched", () => {
    seed("logged out by user");
    const r = clearDisabledCredential("openai-codex", dbPath);
    expect(r.cleared).toBe(1);
    expect(r.identity).toBe("email:operator@example.com");
    const row = read("openai-codex")!;
    expect(row.disabled_cause).toBeNull();           // re-enabled
    expect(row.data).toContain("TOKEN-DO-NOT-TOUCH"); // token blob preserved verbatim
  });

  test("no-op when the credential is already active (disabled_cause null)", () => {
    seed(null);
    const r = clearDisabledCredential("openai-codex", dbPath);
    expect(r.cleared).toBe(0);
    expect(r.reason).toBe("already active");
  });

  test("no-op for a provider with no row", () => {
    seed("logged out by user");
    const r = clearDisabledCredential("anthropic", dbPath);
    expect(r.cleared).toBe(0);
    expect(read("openai-codex")!.disabled_cause).toBe("logged out by user"); // unrelated row untouched
  });

  test("missing vault and empty provider fail closed (0 cleared, never throws)", () => {
    expect(clearDisabledCredential("openai-codex", join(tmpdir(), "definitely-not-here.db")).cleared).toBe(0);
    expect(clearDisabledCredential("", dbPath).cleared).toBe(0);
  });
});

/** Seed a mixed vault: two normal oauth logins, an ORPHAN oauth (broker id with no Settings descriptor),
 *  and an API-key credential that must never be deleted by an OAuth sign-out. */
function seedMixed(): void {
  const db = new Database(dbPath);
  db.exec("create table auth_credentials (id integer primary key, provider text, credential_type text, data text, disabled_cause text, identity_key text)");
  const ins = db.query("insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key) values (?,?,?,?,?)");
  ins.run("anthropic", "oauth", '{"access":"A"}', null, "email:a@x.com");
  ins.run("openai-codex", "oauth", '{"access":"O"}', null, "email:o@x.com");
  ins.run("google-antigravity", "oauth", '{"access":"G"}', null, "sub:orphan"); // orphan — no UI card
  ins.run("openrouter", "api", '{"key":"KEEP-ME"}', null, "key");                // API key — must survive
  db.close();
}
function count(where = ""): number {
  const db = new Database(dbPath, { readonly: true });
  try { return (db.query(`select count(*) as n from auth_credentials ${where}`).get() as { n: number }).n; }
  finally { db.close(); }
}

describe("disconnectCredential", () => {
  test("DELETES the oauth row for a provider (real clear, not a soft-disable)", () => {
    seedMixed();
    const r = disconnectCredential("anthropic", dbPath);
    expect(r.removed).toBe(1);
    expect(read("anthropic")).toBeNull();          // row (and its token blob) gone
    expect(read("openai-codex")).not.toBeNull();   // other logins untouched
    expect(count("where credential_type = 'api'")).toBe(1); // API key survives
  });

  test("never deletes an API-key row (scoped to credential_type='oauth')", () => {
    seedMixed();
    const r = disconnectCredential("openrouter", dbPath); // openrouter's row is an api key, not oauth
    expect(r.removed).toBe(0);
    expect(read("openrouter")!.data).toContain("KEEP-ME");
  });

  test("missing provider / vault fail closed (0 removed, never throws)", () => {
    expect(disconnectCredential("", dbPath).removed).toBe(0);
    expect(disconnectCredential("anthropic", join(tmpdir(), "nope.db")).removed).toBe(0);
  });
});

describe("clearAllOauthCredentials", () => {
  test("removes EVERY oauth login (including orphans) but keeps API keys", () => {
    seedMixed();
    const r = clearAllOauthCredentials(dbPath);
    expect(r.removed).toBe(3); // anthropic + openai-codex + google-antigravity (orphan)
    expect(count("where credential_type = 'oauth'")).toBe(0);
    expect(count("where credential_type = 'api'")).toBe(1); // API key untouched
    expect(read("openrouter")!.data).toContain("KEEP-ME");
  });

  test("missing vault fails closed (0 removed)", () => {
    expect(clearAllOauthCredentials(join(tmpdir(), "nope.db")).removed).toBe(0);
  });
});

// ---------------------------------------------------------------------------------------------------
// ADR-0316: a login is confirmed by the VAULT, not by the broker's exit code.
// ---------------------------------------------------------------------------------------------------

const SNAP_PROVIDER = "openai-codex";
const snapDirs: string[] = [];
afterEach(() => { for (const d of snapDirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

/** A throwaway vault carrying omp's REAL `auth_credentials` shape, including the `updated_at` /
 *  `created_at` defaults the fingerprint depends on (copied from a live agent.db). */
function snapVault(): string {
  const dir = mkdtempSync(join(tmpdir(), "lucid-snap-"));
  snapDirs.push(dir);
  const p = join(dir, "agent.db");
  const db = new Database(p);
  db.exec(`CREATE TABLE auth_credentials (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    provider TEXT NOT NULL,
    credential_type TEXT NOT NULL,
    data TEXT NOT NULL,
    disabled_cause TEXT DEFAULT NULL,
    identity_key TEXT DEFAULT NULL,
    created_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)),
    updated_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER))
  )`);
  db.close();
  return p;
}
function snapRun(p: string, sql: string, ...args: (string | number | null)[]): void {
  const db = new Database(p);
  try { db.query(sql).run(...args as never[]); } finally { db.close(); }
}
/** What omp's `auth-broker login` effectively does: land an oauth row for one identity. */
function snapLogin(p: string, token: string, updatedAt = 1_700_000_000, disabled: string | null = null, identity: string | null = "email:a@example.com"): void {
  snapRun(p, "insert into auth_credentials (provider, credential_type, data, disabled_cause, updated_at, identity_key) values (?,?,?,?,?,?)",
    SNAP_PROVIDER, "oauth", token, disabled, updatedAt, identity);
}
function causes(p: string): Record<string, string | null> {
  const db = new Database(p, { readonly: true });
  try {
    const rows = db.query("select identity_key, disabled_cause from auth_credentials where credential_type = 'oauth' order by id").all() as { identity_key: string | null; disabled_cause: string | null }[];
    return Object.fromEntries(rows.map((r) => [r.identity_key ?? "(none)", r.disabled_cause]));
  } finally { db.close(); }
}

describe("credentialSnapshot", () => {
  test("absent vault file is an empty snapshot, and never throws", () => {
    expect(credentialSnapshot(SNAP_PROVIDER, join(tmpdir(), "lucid-no-such-dir", "agent.db"))).toEqual([]);
  });

  test("an unreadable vault is an empty snapshot instead of throwing", () => {
    const dir = mkdtempSync(join(tmpdir(), "lucid-snap-"));
    snapDirs.push(dir);
    const p = join(dir, "agent.db");
    writeFileSync(p, "this is not a database");
    expect(credentialSnapshot(SNAP_PROVIDER, p)).toEqual([]);
  });

  test("an API-key row is NOT reported as an OAuth login", () => {
    const p = snapVault();
    snapRun(p, "insert into auth_credentials (provider, credential_type, data) values (?,?,?)", SNAP_PROVIDER, "api_key", "sk-live");
    expect(credentialSnapshot(SNAP_PROVIDER, p)).toEqual([]);
  });

  test("lists EVERY oauth identity, disabled ones included", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_001, "lucid:inactive-account", "email:b@example.com");
    expect(credentialSnapshot(SNAP_PROVIDER, p).map((r) => r.identityKey)).toEqual(["email:a@example.com", "email:b@example.com"]);
  });

  test("never carries the token blob itself, only a hash of it", () => {
    const p = snapVault();
    snapLogin(p, "super-secret-refresh-token");
    expect(JSON.stringify(credentialSnapshot(SNAP_PROVIDER, p))).not.toContain("super-secret-refresh-token");
  });
});

describe("landedIdentity", () => {
  test("a first-ever login is detected with its identity", () => {
    const p = snapVault();
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapLogin(p, "tok-1");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toEqual({ identityKey: "email:a@example.com" });
  });

  // P-ACCT.2: the case this increment exists for. A second account lands BESIDE the first.
  test("a second account's login names the NEW identity", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapLogin(p, "tok-b", 1_700_000_005, null, "email:b@example.com");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toEqual({ identityKey: "email:b@example.com" });
  });

  // The running omp refreshes the signed-in account's token while the browser sign-in is open; the new row
  // still wins, even when the refresh is the later write.
  test("a new row wins over a concurrent token refresh of the existing account", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapLogin(p, "tok-b", 1_700_000_005, null, "email:b@example.com");
    snapRun(p, "update auth_credentials set data = ?, updated_at = ? where identity_key = ?", "tok-a-refreshed", 1_700_000_009, "email:a@example.com");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toEqual({ identityKey: "email:b@example.com" });
  });

  // omp upserts by identity: signing in to the same account again rewrites its row.
  test("a re-login that rewrites the blob within the same updated_at tick is detected", () => {
    const p = snapVault();
    snapLogin(p, "tok-1", 1_700_000_000);
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapRun(p, "update auth_credentials set data = ? where provider = ?", "tok-2-fresh", SNAP_PROVIDER);
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toEqual({ identityKey: "email:a@example.com" });
  });

  test("a bumped updated_at alone is detected", () => {
    const p = snapVault();
    snapLogin(p, "tok-1", 1_700_000_000);
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapRun(p, "update auth_credentials set updated_at = ? where provider = ?", 1_700_000_099, SNAP_PROVIDER);
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toEqual({ identityKey: "email:a@example.com" });
  });

  // The anti-resurrection guarantee: a failed login must not read as success, or the caller would re-arm a
  // credential the user deliberately logged out of.
  test("a failed login that changed nothing lands nothing, logged out or not", () => {
    const p = snapVault();
    snapLogin(p, "tok-1", 1_700_000_000, "logged out by user");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toBeUndefined();
  });

  test("a login that left no row, or an unreadable vault after it, lands nothing", () => {
    const p = snapVault();
    expect(landedIdentity(credentialSnapshot(SNAP_PROVIDER, p), credentialSnapshot(SNAP_PROVIDER, p), true)).toBeUndefined();
    snapLogin(p, "tok-1");
    expect(landedIdentity(credentialSnapshot(SNAP_PROVIDER, p), [], true)).toBeUndefined();
  });

  // P-ACCT.2 (ADR-0831), review item 5: the user clicks "Add another account", closes the browser without
  // signing in, and the broker exits non-zero; meanwhile the running omp refreshed the signed-in account's
  // token. That rewrite is NOT a login: accepting it would activate the account and respawn omp for nothing.
  test("an abandoned add during a token refresh of the signed-in account lands nothing", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_001, "lucid:inactive-account", "email:b@example.com");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapRun(p, "update auth_credentials set data = ?, updated_at = ? where identity_key = ?", "tok-a-refreshed", 1_700_000_050, "email:a@example.com");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), false)).toBeUndefined();
  });

  test("a re-login to the signed-in account counts when the broker exited 0", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapRun(p, "update auth_credentials set data = ?, updated_at = ? where identity_key = ?", "tok-a-fresh", 1_700_000_050, "email:a@example.com");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toEqual({ identityKey: "email:a@example.com" });
  });

  // ADR-0316 still holds where omp cannot have written on its own: it never refreshes a parked or logged-out
  // row, so a rewrite there is a login even when the broker exits non-zero after writing a good token.
  test("a rewritten PARKED or logged-out row lands even on a non-zero broker exit", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_001, "logged out by user", "email:b@example.com");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapRun(p, "update auth_credentials set data = ?, updated_at = ? where identity_key = ?", "tok-b-fresh", 1_700_000_050, "email:b@example.com");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), false)).toEqual({ identityKey: "email:b@example.com" });
  });

  test("a NEW row lands on a non-zero broker exit too", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapLogin(p, "tok-b", 1_700_000_005, null, "email:b@example.com");
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), false)).toEqual({ identityKey: "email:b@example.com" });
  });

  test("an OLDER updated_at with an identical blob lands nothing (clock skew)", () => {
    const p = snapVault();
    snapLogin(p, "tok-1", 1_700_000_000);
    const before = credentialSnapshot(SNAP_PROVIDER, p);
    snapRun(p, "update auth_credentials set updated_at = ? where provider = ?", 1_699_999_000, SNAP_PROVIDER);
    expect(landedIdentity(before, credentialSnapshot(SNAP_PROVIDER, p), true)).toBeUndefined();
  });
});

describe("activateLandedIdentity (P-ACCT.2)", () => {
  test("the new account is the one active row; the old one is parked under LUCID's cause, not deleted", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_005, null, "email:b@example.com");
    const r = activateLandedIdentity(SNAP_PROVIDER, "email:b@example.com", p);
    expect(r).toEqual({ parked: 1, unparked: 0 });
    expect(causes(p)).toEqual({ "email:a@example.com": "lucid:inactive-account", "email:b@example.com": null });
  });

  test("a stale logout flag on the signed-in identity is cleared; a parked third account stays parked", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_005, "logged out by user", "email:b@example.com");
    snapLogin(p, "tok-c", 1_700_000_006, "lucid:inactive-account", "email:c@example.com");
    activateLandedIdentity(SNAP_PROVIDER, "email:b@example.com", p);
    expect(causes(p)).toEqual({ "email:a@example.com": "lucid:inactive-account", "email:b@example.com": null, "email:c@example.com": "lucid:inactive-account" });
  });

  test("another identity omp disabled for its own reason is never touched", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, "logged out by user", "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_005, null, "email:b@example.com");
    activateLandedIdentity(SNAP_PROVIDER, "email:b@example.com", p);
    expect(causes(p)["email:a@example.com"]).toBe("logged out by user");
  });

  test("the token blobs are never touched, and a missing vault fails closed", () => {
    const p = snapVault();
    snapLogin(p, "TOKEN-A", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "TOKEN-B", 1_700_000_005, null, "email:b@example.com");
    activateLandedIdentity(SNAP_PROVIDER, "email:b@example.com", p);
    const db = new Database(p, { readonly: true });
    try { expect((db.query("select data from auth_credentials order by id").all() as { data: string }[]).map((r) => r.data)).toEqual(["TOKEN-A", "TOKEN-B"]); }
    finally { db.close(); }
    expect(activateLandedIdentity(SNAP_PROVIDER, "email:b@example.com", join(tmpdir(), "nope.db"))).toMatchObject({ parked: 0, unparked: 0 });
  });
});

// P-ACCT.2 (ADR-0831), review item 2: two active identities left behind by a lingering broker (or LUCID quitting
// mid-login) are reduced to one at engine start and before each omp spawn, or omp rotates between them.
describe("enforceOneActiveOauth (P-ACCT.2)", () => {
  const OTHER = "anthropic";
  function blobs(p: string): string[] {
    const db = new Database(p, { readonly: true });
    try { return (db.query("select data from auth_credentials order by id").all() as { data: string }[]).map((r) => r.data); }
    finally { db.close(); }
  }

  test("keeps the account LUCID has on record as active and parks the other, token intact", () => {
    const p = snapVault();
    snapLogin(p, "TOKEN-A", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "TOKEN-B", 1_700_000_005, null, "email:b@example.com"); // landed, but the broker never exited
    const r = enforceOneActiveOauth((provider) => (provider === SNAP_PROVIDER ? "oauth:email:a@example.com" : undefined), p);
    expect(r).toEqual([{ provider: SNAP_PROVIDER, kept: "email:a@example.com", parked: 1 }]);
    expect(causes(p)).toEqual({ "email:a@example.com": null, "email:b@example.com": "lucid:inactive-account" });
    expect(blobs(p)).toEqual(["TOKEN-A", "TOKEN-B"]);
  });

  test("with no account on record (or one that is gone), the newest login stays active", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_005, null, "email:b@example.com");
    enforceOneActiveOauth(() => "oauth:email:removed@example.com", p);
    expect(causes(p)).toEqual({ "email:a@example.com": "lucid:inactive-account", "email:b@example.com": null });
  });

  test("one active account, parked accounts and omp-disabled rows are left exactly as they are", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapLogin(p, "tok-b", 1_700_000_005, "lucid:inactive-account", "email:b@example.com");
    snapLogin(p, "tok-c", 1_700_000_006, "logged out by user", "email:c@example.com");
    expect(enforceOneActiveOauth(() => "oauth:email:b@example.com", p)).toEqual([]);
    expect(causes(p)).toEqual({ "email:a@example.com": null, "email:b@example.com": "lucid:inactive-account", "email:c@example.com": "logged out by user" });
  });

  test("each provider is judged on its own; a missing vault is a no-op", () => {
    const p = snapVault();
    snapLogin(p, "tok-a", 1_700_000_000, null, "email:a@example.com");
    snapRun(p, "insert into auth_credentials (provider, credential_type, data, identity_key) values (?,?,?,?)", OTHER, "oauth", "tok-x", "email:x@example.com");
    expect(enforceOneActiveOauth(() => undefined, p)).toEqual([]);
    expect(Object.values(causes(p))).toEqual([null, null]);
    expect(enforceOneActiveOauth(() => undefined, join(tmpdir(), "lucid-no-such-dir", "agent.db"))).toEqual([]);
  });
});

test("a sign-out that the store does not take says so", () => {
  const dir = mkdtempSync(join(tmpdir(), "signout-"));
  const path = join(dir, "agent.db");
  writeFileSync(path, "not a database, and long enough to be read as one: ".repeat(40));
  try {
    expect(clearAllOauthCredentials(path)).toMatchObject({ removed: 0, failed: true });
    expect(disconnectCredential("anthropic", path)).toMatchObject({ removed: 0, failed: true });
    expect(clearAllOauthCredentials(join(dir, "none.db")).failed).toBeUndefined();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
