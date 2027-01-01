// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/auth_vault.ts - a narrow, read-before-write helper over omp's credential vault
// (~/.omp/agent/agent.db, table `auth_credentials`).
//
// Why this exists: omp's `auth-broker login` writes a fresh OAuth token but does NOT clear a stale
// `disabled_cause` left by a prior `auth-broker logout` ("logged out by user"). omp only counts a
// credential as active when that column is null, so a valid, just-fetched token stays ignored - and
// because `logout` disables (rather than deletes) the row, re-clicking "Connect via OAuth" can never
// escape it. We compensate by clearing ONLY that flag after a successful login (see dev.ts), and via a
// one-shot CLI (tools/omp_auth_reenable.ts).
//
// This NEVER touches the token blob, identity, or any other column - it only nulls `disabled_cause`,
// which is exactly what a successful login should have done. Best-effort: any failure (missing/locked
// db, schema drift in a future omp) is swallowed and reported as "0 cleared", never thrown. It is a
// convenience repair, NOT the security gate (invariant #3 is about the scanner, not this).

import { homedir } from "node:os";
import { join } from "node:path";
import { existsSync } from "node:fs";
import { Database } from "bun:sqlite";
import { LUCID_INACTIVE_CAUSE, oneActiveKeep, type OauthRowLite } from "./account_policy.ts"; // P-ACCT.1 (ADR-0375), P-ACCT.2 (ADR-0831)

/** Default profile vault, or an explicit path (tests / overrides). */
export function vaultPath(explicit?: string): string {
  return explicit ?? join(homedir(), ".omp", "agent", "agent.db");
}

export interface ReenableResult { cleared: number; identity?: string; reason?: string }

/** Clear a stale `disabled_cause` for `provider` so a valid-but-flagged credential is honored again.
 *  Returns the number of rows re-enabled (0 = nothing was disabled, or any failure). Read-before-write:
 *  it only writes when a disabled row actually exists, and only the one column. */
export function clearDisabledCredential(provider: string, dbPath?: string): ReenableResult {
  const p = vaultPath(dbPath);
  if (!provider) return { cleared: 0, reason: "no provider" };
  if (!existsSync(p)) return { cleared: 0, reason: "vault not found" };
  try {
    const db = new Database(p); // read-write
    try {
      db.exec("PRAGMA busy_timeout = 2000"); // tolerate the running app holding a brief lock
      const row = db.query("select identity_key, disabled_cause from auth_credentials where provider = ?")
        .get(provider) as { identity_key: string | null; disabled_cause: string | null } | null;
      if (!row) return { cleared: 0, reason: "no credential for provider" };
      if (!row.disabled_cause) return { cleared: 0, identity: row.identity_key ?? undefined, reason: "already active" };
      const res = db.query("update auth_credentials set disabled_cause = null where provider = ? and disabled_cause is not null").run(provider);
      return { cleared: Number(res.changes ?? 0), identity: row.identity_key ?? undefined };
    } finally { db.close(); }
  } catch (e) {
    return { cleared: 0, reason: String((e as Error)?.message ?? e) };
  }
}

/** `failed`: the store was there and did not take the change. */
export interface DisconnectResult { removed: number; reason?: string; failed?: true }

/** Authoritatively DISCONNECT an OAuth login: DELETE the credential row(s) for `provider`. omp's own
 *  `auth-broker logout` only sets `disabled_cause` (a soft-disable that leaves the token blob in `data`),
 *  and on a cold/reinstalled machine that spawn can even time out — so the Settings list keeps showing the
 *  provider "connected". Deleting the row is the real clear: the token (in the `data` column) is gone and
 *  `providerAuth()` — which reads this same table — reflects it immediately, regardless of omp's state. A
 *  later "Connect via OAuth" re-creates a fresh row (and never inherits a stale `disabled_cause`). Scoped to
 *  `credential_type='oauth'` so API-key rows are never touched. Best-effort: failures return { removed: 0 }. */
export function disconnectCredential(provider: string, dbPath?: string): DisconnectResult {
  const p = vaultPath(dbPath);
  if (!provider) return { removed: 0, reason: "no provider" };
  if (!existsSync(p)) return { removed: 0, reason: "vault not found" };
  try {
    const db = new Database(p); // read-write
    try {
      db.exec("PRAGMA busy_timeout = 2000"); // tolerate the running app holding a brief lock
      const res = db.query("delete from auth_credentials where provider = ? and credential_type = 'oauth'").run(provider);
      return { removed: Number(res.changes ?? 0) };
    } finally { db.close(); }
  } catch (e) {
    return { removed: 0, reason: String((e as Error)?.message ?? e), failed: true };
  }
}

/** Clear EVERY OAuth login at once — the "sign out of all providers" reset. Deletes all
 *  `credential_type='oauth'` rows, INCLUDING orphans the per-provider Disconnect can't reach: a login whose
 *  omp broker id has no matching Settings descriptor (e.g. `google-antigravity`), or a provider surfaced as
 *  key-only (`canOauth:false`, e.g. a `perplexity` oauth). Never touches API-key credentials. Best-effort. */
export function clearAllOauthCredentials(dbPath?: string): DisconnectResult {
  const p = vaultPath(dbPath);
  if (!existsSync(p)) return { removed: 0, reason: "vault not found" };
  try {
    const db = new Database(p); // read-write
    try {
      db.exec("PRAGMA busy_timeout = 2000");
      const res = db.query("delete from auth_credentials where credential_type = 'oauth'").run();
      return { removed: Number(res.changes ?? 0) };
    } finally { db.close(); }
  } catch (e) {
    return { removed: 0, reason: String((e as Error)?.message ?? e), failed: true };
  }
}

// ── P-ACCT.1 (ADR-0375): named multi-account switching over omp's own soft-disable column. ──────────
// omp's active-credential selection is `WHERE disabled_cause IS NULL`, its token refresh touches only
// active rows, and nothing in omp ever CLEARS the column (its own delete SETS it). So parking a row
// under LUCID's cause is stable, reversible, and invisible to omp's other bookkeeping. These helpers
// only ever move rows between NULL and LUCID_INACTIVE_CAUSE: a row omp disabled for its own reason
// (logout, rotation) is never resurrected here, that is clearDisabledCredential's explicit-repair job.

/** One OAuth row for account derivation: active rows plus LUCID-parked rows only. */
export function listOauthRows(provider: string, dbPath?: string): OauthRowLite[] {
  const p = vaultPath(dbPath);
  if (!provider || !existsSync(p)) return [];
  try {
    const db = new Database(p, { readonly: true });
    try {
      return db.query(
        "select identity_key as identityKey, disabled_cause as disabledCause from auth_credentials where provider = ? and credential_type = 'oauth' and (disabled_cause is null or disabled_cause = ?) order by id asc",
      ).all(provider, LUCID_INACTIVE_CAUSE) as OauthRowLite[];
    } finally { db.close(); }
  } catch { return []; }
}

export interface AccountApplyResult { parked: number; unparked: number; reason?: string }

/** Make ONE OAuth identity the provider's active credential: unpark its rows (only LUCID's cause),
 *  park every OTHER active oauth row. One transaction, so a crash never leaves zero active rows for a
 *  provider that had one. `identityKey` null targets the legacy no-identity row. */
export function activateOauthIdentity(provider: string, identityKey: string | null, dbPath?: string): AccountApplyResult {
  const p = vaultPath(dbPath);
  if (!provider) return { parked: 0, unparked: 0, reason: "no provider" };
  if (!existsSync(p)) return { parked: 0, unparked: 0, reason: "vault not found" };
  try {
    const db = new Database(p);
    try {
      db.exec("PRAGMA busy_timeout = 2000");
      db.exec("BEGIN IMMEDIATE");
      try {
        const un = identityKey === null
          ? db.query("update auth_credentials set disabled_cause = null where provider = ? and credential_type = 'oauth' and identity_key is null and disabled_cause = ?").run(provider, LUCID_INACTIVE_CAUSE)
          : db.query("update auth_credentials set disabled_cause = null where provider = ? and credential_type = 'oauth' and identity_key = ? and disabled_cause = ?").run(provider, identityKey, LUCID_INACTIVE_CAUSE);
        const parked = parkOtherIdentities(db, provider, identityKey);
        db.exec("COMMIT");
        return { parked, unparked: Number(un.changes ?? 0) };
      } catch (e) { db.exec("ROLLBACK"); throw e; }
    } finally { db.close(); }
  } catch (e) {
    return { parked: 0, unparked: 0, reason: String((e as Error)?.message ?? e) };
  }
}

/** Park every ACTIVE oauth row of `provider` whose identity is not `keep` under LUCID's cause (lossless: only
 *  `disabled_cause` moves, never the token). Returns the rows parked. Callers own the transaction. */
function parkOtherIdentities(db: Database, provider: string, keep: string | null): number {
  const res = keep === null
    ? db.query("update auth_credentials set disabled_cause = ? where provider = ? and credential_type = 'oauth' and identity_key is not null and disabled_cause is null").run(LUCID_INACTIVE_CAUSE, provider)
    : db.query("update auth_credentials set disabled_cause = ? where provider = ? and credential_type = 'oauth' and (identity_key is null or identity_key != ?) and disabled_cause is null").run(LUCID_INACTIVE_CAUSE, provider, keep);
  return Number(res.changes ?? 0);
}

/** P-ACCT.2 (ADR-0831): the invariant "one active OAuth account per provider", enforced at engine start and
 *  before every omp spawn. A login only lands through the broker's exit handler, so a lingering broker, or
 *  LUCID quitting mid-login, can leave the new identity active beside the old one, and omp then rotates
 *  between them on a usage limit on its own. For every provider with more than one active identity this keeps
 *  the one `activeIdFor(provider)` names (else the newest, `oneActiveKeep`) and parks the rest under LUCID's
 *  cause, switchable back without re-auth. Rows omp disabled for its own reasons are never touched. The common
 *  case (nothing to fix) is a read; the write lock is taken only when a provider needs it. Best-effort. */
export function enforceOneActiveOauth(activeIdFor: (provider: string) => string | undefined, dbPath?: string): { provider: string; kept: string | null; parked: number }[] {
  const p = vaultPath(dbPath);
  if (!existsSync(p)) return [];
  type Active = { provider: string; identityKey: string | null; updatedAt: number };
  const plans = (db: Database): { provider: string; keep: string | null }[] => {
    const rows = db.query("select provider, identity_key as identityKey, updated_at as updatedAt from auth_credentials where credential_type = 'oauth' and disabled_cause is null").all() as Active[];
    const byProvider = new Map<string, Active[]>();
    for (const r of rows) {
      const list = byProvider.get(r.provider);
      if (list) list.push(r); else byProvider.set(r.provider, [r]);
    }
    return [...byProvider].flatMap(([provider, active]) => {
      const keep = oneActiveKeep(active, activeIdFor(provider));
      return keep ? [{ provider, keep: keep.identityKey }] : [];
    });
  };
  try {
    const db = new Database(p);
    try {
      db.exec("PRAGMA busy_timeout = 2000");
      if (!plans(db).length) return [];
      db.exec("BEGIN IMMEDIATE");
      try {
        const out = plans(db).map(({ provider, keep }) => ({ provider, kept: keep, parked: parkOtherIdentities(db, provider, keep) }));
        db.exec("COMMIT");
        return out;
      } catch (e) { db.exec("ROLLBACK"); throw e; }
    } finally { db.close(); }
  } catch { return []; }
}

/** Park EVERY active oauth row for `provider` under LUCID's cause, so an env API key (which stored
 *  OAuth would otherwise outrank) becomes the credential omp resolves. Reversed by activateOauthIdentity. */
export function parkAllOauth(provider: string, dbPath?: string): AccountApplyResult {
  const p = vaultPath(dbPath);
  if (!provider) return { parked: 0, unparked: 0, reason: "no provider" };
  if (!existsSync(p)) return { parked: 0, unparked: 0, reason: "vault not found" };
  try {
    const db = new Database(p);
    try {
      db.exec("PRAGMA busy_timeout = 2000");
      const res = db.query("update auth_credentials set disabled_cause = ? where provider = ? and credential_type = 'oauth' and disabled_cause is null").run(LUCID_INACTIVE_CAUSE, provider);
      return { parked: Number(res.changes ?? 0), unparked: 0 };
    } finally { db.close(); }
  } catch (e) {
    return { parked: 0, unparked: 0, reason: String((e as Error)?.message ?? e) };
  }
}

/** Disconnect ONE identity (DELETE its rows, token blob included), leaving the provider's other
 *  accounts alone; the multi-account sibling of disconnectCredential. `identityKey` null targets the
 *  legacy no-identity row. */
export function disconnectOauthIdentity(provider: string, identityKey: string | null, dbPath?: string): DisconnectResult {
  const p = vaultPath(dbPath);
  if (!provider) return { removed: 0, reason: "no provider" };
  if (!existsSync(p)) return { removed: 0, reason: "vault not found" };
  try {
    const db = new Database(p);
    try {
      db.exec("PRAGMA busy_timeout = 2000");
      const res = identityKey === null
        ? db.query("delete from auth_credentials where provider = ? and credential_type = 'oauth' and identity_key is null").run(provider)
        : db.query("delete from auth_credentials where provider = ? and credential_type = 'oauth' and identity_key = ?").run(provider, identityKey);
      return { removed: Number(res.changes ?? 0) };
    } finally { db.close(); }
  } catch (e) {
    return { removed: 0, reason: String((e as Error)?.message ?? e) };
  }
}

/** A cheap, READ-ONLY snapshot of EVERY OAuth row a provider holds (one per identity, P-ACCT.1), whatever
 *  its disabled state - just enough to tell which identity a later login wrote. `dataHash` is a
 *  non-cryptographic hash of the token blob (change detection only; never logged, never used as a secret).
 *  Scoped to `credential_type='oauth'` so a coexisting API-key row can't be mistaken for a login. No rows,
 *  or any failure, is an empty snapshot - consistent with the best-effort contract above. */
export interface OauthRowPrint { id: number; identityKey: string | null; updatedAt: number; dataHash: string; /** disabled_cause is null */ active: boolean }
export type CredentialSnapshot = OauthRowPrint[];

export function credentialSnapshot(provider: string, dbPath?: string): CredentialSnapshot {
  const p = vaultPath(dbPath);
  if (!provider || !existsSync(p)) return [];
  try {
    const db = new Database(p, { readonly: true });
    try {
      const rows = db.query("select id, identity_key, data, updated_at, disabled_cause from auth_credentials where provider = ? and credential_type = 'oauth' order by id asc")
        .all(provider) as { id: number; identity_key: string | null; data: string | null; updated_at: number | null; disabled_cause: string | null }[];
      return rows.map((r) => ({ id: Number(r.id), identityKey: r.identity_key ?? null, updatedAt: Number(r.updated_at ?? 0), dataHash: String(Bun.hash(r.data ?? "")), active: r.disabled_cause === null }));
    } finally { db.close(); }
  } catch { return []; }
}

/** P-ACCT.2: the identity a login attempt landed, or undefined when no fresh token was written. A NEW row
 *  (a second account, or a first login) wins over a rewritten one; among equals the newest `updated_at`
 *  wins. The exit code is not needed to accept a new row or a rewritten PARKED row (a re-login to a parked
 *  or logged-out identity): the broker can exit non-zero after writing a good token (ADR-0316). A rewritten
 *  row that was ACTIVE before is different: the running omp refreshes the signed-in account's token on its
 *  own while the browser is open, so an abandoned "Add another account" looks exactly like that. It counts
 *  only when the broker exited 0 (`exitedOk`), otherwise the abandoned add would switch the user's account. */
export function landedIdentity(before: CredentialSnapshot, after: CredentialSnapshot, exitedOk: boolean): { identityKey: string | null } | undefined {
  const old = new Map(before.map((r) => [r.id, r]));
  const newest = (rows: OauthRowPrint[]): OauthRowPrint | undefined => rows.reduce<OauthRowPrint | undefined>((a, r) => (!a || r.updatedAt >= a.updatedAt ? r : a), undefined);
  const added = newest(after.filter((r) => !old.has(r.id)));
  if (added) return { identityKey: added.identityKey };
  const changed = newest(after.filter((r) => {
    const o = old.get(r.id)!;
    if (o.active && !exitedOk) return false;
    return r.dataHash !== o.dataHash || r.updatedAt > o.updatedAt;
  }));
  return changed ? { identityKey: changed.identityKey } : undefined;
}

/** P-ACCT.2: the user just signed in to `identityKey`, so it becomes the provider's ONE active account: its
 *  rows lose ANY disabled cause (a stale omp logout flag included, the repair clearDisabledCredential does),
 *  and every OTHER active oauth row is parked under LUCID's cause, switchable back without re-auth. One
 *  transaction. Other identities omp disabled for its own reasons stay untouched. Before this, a login
 *  cleared the disabled cause of EVERY row for the provider, waking parked accounts the user had set aside. */
export function activateLandedIdentity(provider: string, identityKey: string | null, dbPath?: string): AccountApplyResult {
  const p = vaultPath(dbPath);
  if (!provider) return { parked: 0, unparked: 0, reason: "no provider" };
  if (!existsSync(p)) return { parked: 0, unparked: 0, reason: "vault not found" };
  try {
    const db = new Database(p);
    try {
      db.exec("PRAGMA busy_timeout = 2000");
      db.exec("BEGIN IMMEDIATE");
      try {
        const un = identityKey === null
          ? db.query("update auth_credentials set disabled_cause = null where provider = ? and credential_type = 'oauth' and identity_key is null and disabled_cause is not null").run(provider)
          : db.query("update auth_credentials set disabled_cause = null where provider = ? and credential_type = 'oauth' and identity_key = ? and disabled_cause is not null").run(provider, identityKey);
        const parked = parkOtherIdentities(db, provider, identityKey);
        db.exec("COMMIT");
        return { parked, unparked: Number(un.changes ?? 0) };
      } catch (e) { db.exec("ROLLBACK"); throw e; }
    } finally { db.close(); }
  } catch (e) {
    return { parked: 0, unparked: 0, reason: String((e as Error)?.message ?? e) };
  }
}
