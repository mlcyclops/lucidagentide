// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-VAULT-KEYS.1 (ADR-0472): the engine vault's sealing, master-key lifecycle and fail-closed rules.
// Logic tests inject an in-memory OsKeyStore through _setVaultBackendForTest; the race test uses two
// real processes with a file-backed fake; the DPAPI test runs the real bun:ffi backend on Windows only.

import { afterAll, afterEach, describe, expect, test } from "bun:test";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import {
  _setVaultBackendForTest, asRead, dpapi, keyringAnswered, metaOf, mutateVault, openSealed, openVault, readKeyringInBackground, readVault, sealEntries, sealSecrets, SECRETS_FILE, updateVault, vaultDerivedKey, vaultStatus, withFileLock,
  type MasterMiss, type MasterRead, type OsKeyStore,
} from "./engine_vault.ts";

const dirs: string[] = [];
function scratch(): string {
  const d = mkdtempSync(join(tmpdir(), "lucid-vault-"));
  dirs.push(d);
  return join(d, "lucid-engine-vault");
}
afterEach(() => _setVaultBackendForTest(null));
afterAll(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });
const quiet = <T>(fn: () => T): T => {
  const orig = console.error; console.error = () => {};
  try { return fn(); } finally { console.error = orig; }
};

interface FakeStore extends OsKeyStore { creates: number }
/** An in-memory OS key store: `key` = an existing master record, `fail` = a record that cannot be read. */
function fakeStore(key: Buffer | null = null, fail?: MasterMiss): FakeStore {
  let held = key ? Buffer.from(key) : null;
  const store: FakeStore = {
    kind: "dpapi",
    creates: 0,
    read: () => fail ?? (held ? Buffer.from(held) : { missing: "absent" }),
    create: (k) => { held = Buffer.from(k); store.creates++; return true; },
  };
  return store;
}
const useStore = (store: OsKeyStore | null): void => _setVaultBackendForTest(() => store);
/** Set refs (and delete refs) through the real locked delta write. */
const put = (dir: string, set: Record<string, string>, del: string[] = []) => updateVault(dir, { set, del });
const MAP = { "key:OPENAI_API_KEY": "sk-test-ROUNDTRIP-1234", "mcp:docs": "tok-ROUNDTRIP-5678" };

describe("sealing", () => {
  test("seal/open round trip; the record carries the key id and no plaintext", () => {
    const key = randomBytes(32);
    const sealed = sealSecrets(key, MAP);
    expect(sealed).toMatchObject({ v: 1, alg: "A256GCM" });
    expect(sealed.kid).toBe(createHash("sha256").update(key).digest("hex").slice(0, 16));
    expect(JSON.stringify(sealed)).not.toContain("ROUNDTRIP");
    expect(openSealed(key, sealed)).toEqual(MAP);
  });

  test("a wrong key is named by its key id before any decrypt", () => {
    expect(() => openSealed(randomBytes(32), sealSecrets(randomBytes(32), MAP))).toThrow(/different master key/);
  });
});

describe("vault files", () => {
  test("the first write creates one master key and a v2 file; later writes are deltas", () => {
    const dir = scratch();
    const store = fakeStore();
    useStore(store);
    expect(vaultStatus(dir)).toEqual({ custody: "dpapi", state: "ok" });
    expect(readVault(dir)).toEqual({ exists: false, secrets: {}, entries: {} });
    put(dir, MAP);
    expect(store.creates).toBe(1);
    const raw = JSON.parse(readFileSync(join(dir, SECRETS_FILE), "utf8"));
    expect(Object.keys(raw).sort()).toEqual(["alg", "ct", "iv", "kid", "tag", "v"]);
    expect(raw.v).toBe(2); // P-VAULT-V2.1 (ADR-0474): the engine writes only v2
    expect(readVault(dir)).toMatchObject({ exists: true, secrets: MAP, version: 2 });
    put(dir, { "key:A": "1" }); // refs the delta does not name are kept
    expect(store.creates).toBe(1);
    expect(readVault(dir).secrets).toEqual({ ...MAP, "key:A": "1" });
    put(dir, {}, Object.keys(MAP));
    expect(readVault(dir).secrets).toEqual({ "key:A": "1" });
    expect(existsSync(join(dir, "secrets.lock"))).toBe(false);
  });

  test("wrong master key (kid mismatch): unreadable, and the file is untouched", () => {
    const dir = scratch();
    useStore(fakeStore(randomBytes(32)));
    put(dir, MAP);
    const before = readFileSync(join(dir, SECRETS_FILE));
    useStore(fakeStore(randomBytes(32)));
    const r = readVault(dir);
    expect(r.exists).toBe(true);
    expect(r.secrets).toEqual({});
    expect(r.problem).toContain("different master key");
    expect(vaultStatus(dir).state).toBe("unreadable");
    expect(readFileSync(join(dir, SECRETS_FILE)).equals(before)).toBe(true);
  });

  test("tampered ciphertext: unreadable, and the file is untouched", () => {
    const dir = scratch();
    const store = fakeStore(randomBytes(32));
    useStore(store);
    put(dir, MAP);
    const file = join(dir, SECRETS_FILE);
    const raw = JSON.parse(readFileSync(file, "utf8"));
    const ct = Buffer.from(raw.ct, "base64");
    ct[0] = ct[0]! ^ 0xff;
    raw.ct = ct.toString("base64");
    writeFileSync(file, JSON.stringify(raw, null, 2));
    const tampered = readFileSync(file);
    useStore(store); // drop the read memo
    expect(readVault(dir).problem).toContain("authentication failed");
    expect(vaultStatus(dir).state).toBe("unreadable");
    expect(readFileSync(file).equals(tampered)).toBe(true);
  });

  test("a master record that exists but cannot be read is never replaced", () => {
    const dir = scratch();
    useStore(fakeStore(randomBytes(32)));
    put(dir, MAP);
    const before = readFileSync(join(dir, SECRETS_FILE));
    const locked = fakeStore(null, { missing: "unreadable", detail: "keychain locked" });
    useStore(locked);
    expect(vaultStatus(dir)).toMatchObject({ custody: "dpapi", state: "unreadable" });
    expect(() => put(dir, { "key:B": "2" })).toThrow(/unreadable/);
    expect(locked.creates).toBe(0);
    expect(readFileSync(join(dir, SECRETS_FILE)).equals(before)).toBe(true);
    // The same without a secrets file: this machine has a key store, so nothing is kept in plain text.
    expect(vaultStatus(scratch())).toMatchObject({ custody: "dpapi", state: "unreadable" });
  });

  test("an unreadable file is set aside, never overwritten, when a new map is written", () => {
    const dir = scratch();
    useStore(fakeStore(randomBytes(32)));
    put(dir, MAP);
    const before = readFileSync(join(dir, SECRETS_FILE));
    useStore(fakeStore(randomBytes(32)));
    quiet(() => put(dir, { "key:NEW": "n" }));
    const aside = readdirSync(dir).filter((f) => f.startsWith(`${SECRETS_FILE}.unreadable-`));
    expect(aside).toHaveLength(1);
    expect(readFileSync(join(dir, aside[0]!)).equals(before)).toBe(true);
    expect(readVault(dir).secrets).toEqual({ "key:NEW": "n" });
  });

  test("a missing master key over an existing sealed file is refused: no key is minted, nothing is set aside", () => {
    const dir = scratch();
    useStore(fakeStore(randomBytes(32)));
    put(dir, MAP);
    const before = readFileSync(join(dir, SECRETS_FILE));
    const empty = fakeStore(); // the key record is gone (a deleted master.dpapi, a dismissed keyring)
    useStore(empty);
    expect(vaultStatus(dir).state).toBe("unreadable");
    expect(() => put(dir, { "key:NEW": "n" })).toThrow(/master key missing for an existing vault/);
    expect(empty.creates).toBe(0);
    expect(readFileSync(join(dir, SECRETS_FILE)).equals(before)).toBe(true);
    expect(readdirSync(dir).some((f) => f.includes(".unreadable-"))).toBe(false);
  });

  test("a set-aside .unreadable- copy with no key record also refuses a new key; moving it out is the reset", () => {
    const dir = scratch();
    mkdirSync(dir, { recursive: true });
    const aside = join(dir, `${SECRETS_FILE}.unreadable-1700000000000`);
    writeFileSync(aside, JSON.stringify(sealSecrets(randomBytes(32), MAP)));
    const empty = fakeStore();
    useStore(empty);
    expect(vaultStatus(dir)).toMatchObject({ state: "unreadable" });
    expect(vaultStatus(dir).detail).toContain("master key missing");
    expect(() => put(dir, { "key:NEW": "n" })).toThrow(/master key missing for an existing vault/);
    expect(empty.creates).toBe(0);
    rmSync(aside); // the explicit reset: the orphaned sealed data leaves the directory
    useStore(empty);
    put(dir, { "key:NEW": "n" });
    expect(empty.creates).toBe(1);
    expect(readVault(dir).secrets).toEqual({ "key:NEW": "n" });
  });

  test("no OS backend: unavailable, plaintext-file custody, and nothing is created", () => {
    const dir = scratch();
    useStore(null);
    expect(vaultStatus(dir)).toMatchObject({ custody: "plaintext-file", state: "unavailable" });
    expect(() => put(dir, MAP)).toThrow(/no OS vault backend/);
    expect(existsSync(dir)).toBe(false);
  });
});

describe("owner-token lock", () => {
  const lockIn = (): string => { const d = scratch(); mkdirSync(d, { recursive: true }); return join(d, "secrets.lock"); };
  const OLD = Date.now() - 120_000; // well past the 60 s stale age

  test("a lock held by a LIVE process is never stolen, however old; the waiter gives up with an error", () => {
    const lock = lockIn();
    const held = JSON.stringify({ pid: process.pid, token: "someone-else", ts: OLD });
    writeFileSync(lock, held);
    let ran = false;
    expect(() => withFileLock(lock, () => { ran = true; }, { timeoutMs: 150 })).toThrow(/is held by pid/);
    expect(ran).toBe(false);
    expect(readFileSync(lock, "utf8")).toBe(held);
  });

  test("a stale lock whose owner is dead is taken over, and released afterwards", async () => {
    const lock = lockIn();
    const child = Bun.spawn([process.execPath, "-e", "0"], { stdout: "ignore", stderr: "ignore" });
    await child.exited;
    writeFileSync(lock, JSON.stringify({ pid: child.pid, token: "dead-owner", ts: OLD }));
    let sawOurs = "";
    expect(withFileLock(lock, () => { sawOurs = readFileSync(lock, "utf8"); return 7; }, { timeoutMs: 2_000 })).toBe(7);
    expect(JSON.parse(sawOurs).pid).toBe(process.pid);
    expect(existsSync(lock)).toBe(false);
    // The takeover renamed the stale lock to a private name and deleted only that: nothing is left over.
    expect(readdirSync(join(lock, "..")).filter((f) => f.includes(".stale-"))).toEqual([]);
  });

  test("a FRESH lock of a dead owner is still waited for (stale needs age AND a dead pid)", async () => {
    const lock = lockIn();
    const child = Bun.spawn([process.execPath, "-e", "0"], { stdout: "ignore", stderr: "ignore" });
    await child.exited;
    writeFileSync(lock, JSON.stringify({ pid: child.pid, token: "just-died", ts: Date.now() }));
    expect(() => withFileLock(lock, () => 1, { timeoutMs: 150 })).toThrow(/is held by/);
    expect(existsSync(lock)).toBe(true);
  });

  test("release never deletes a lock that no longer carries our token", () => {
    const lock = lockIn();
    const theirs = JSON.stringify({ pid: process.pid, token: "taken-over-by-another", ts: Date.now() });
    withFileLock(lock, () => { writeFileSync(lock, theirs); });
    expect(readFileSync(lock, "utf8")).toBe(theirs);
  });
});

describe("what another build wrote", () => {
  /** The entries as the file holds them, with every field. */
  const stored = (dir: string, key: Buffer): Record<string, Record<string, unknown>> =>
    openVault(key, JSON.parse(readFileSync(join(dir, SECRETS_FILE), "utf8")), 0).entries as unknown as Record<string, Record<string, unknown>>;

  test("fields this build does not know stay with an entry while its value stays, and go with a new value", () => {
    const dir = scratch();
    const key = randomBytes(32);
    useStore(fakeStore(key));
    mkdirSync(dir, { recursive: true });
    const entry = (ref: string): Record<string, unknown> => ({
      ref, label: ref, kind: "pat", source: "typed", addedAt: 1, updatedAt: 1, value: `value-of-${ref}-0001`,
      region: "eu-1", zeta: { deep: [1, 2] }, alpha: null, last4: "0001",
    });
    const written = { git_pat_a: entry("git_pat_a"), git_pat_b: entry("git_pat_b"), git_pat_c: entry("git_pat_c") };
    writeFileSync(join(dir, SECRETS_FILE), JSON.stringify(sealEntries(key, written as never)));

    // Another entry changes, one gets a new label, one a new value.
    updateVault(dir, { set: { other: "another-secret-0002", git_pat_b: "value-of-git_pat_b-0001", git_pat_c: "a-new-value-0003" }, del: [], meta: { git_pat_b: { label: "B" } } });
    const now = stored(dir, key);
    const unknown = { region: "eu-1", zeta: { deep: [1, 2] }, alpha: null };
    expect(now.git_pat_a).toMatchObject(unknown);
    expect(now.git_pat_b).toMatchObject({ ...unknown, label: "B" });
    expect(Object.keys(now.git_pat_b!).slice(-3)).toEqual(["alpha", "region", "zeta"]); // after the known fields, by name
    for (const name of Object.keys(unknown)) expect(now.git_pat_c).not.toHaveProperty(name);
    expect(now.other).not.toHaveProperty("region");
    // The metadata for the UI has the known fields only.
    expect(Object.keys(metaOf(readVault(dir).entries.git_pat_a!)).sort()).toEqual(["addedAt", "kind", "label", "last4", "ref", "source", "updatedAt"]);
    // A write that changes nothing writes nothing.
    const before = readFileSync(join(dir, SECRETS_FILE), "utf8");
    updateVault(dir, { set: { git_pat_a: "value-of-git_pat_a-0001" }, del: [] });
    expect(readFileSync(join(dir, SECRETS_FILE), "utf8")).toBe(before);
  });

  test("a kind, source or scope with a value this build does not know stays as stored until a write sets it", () => {
    const dir = scratch();
    const key = randomBytes(32);
    useStore(fakeStore(key));
    mkdirSync(dir, { recursive: true });
    const foreign = { kind: "certificate", source: "synced", scope: { type: "team", id: 7 } };
    const entry = (ref: string): Record<string, unknown> => ({ ref, label: ref, ...foreign, addedAt: 1, updatedAt: 1, value: `value-of-${ref}-0001`, last4: "0001" });
    const written = { a: entry("a"), b: entry("b"), c: entry("c"), d: entry("d") };
    writeFileSync(join(dir, SECRETS_FILE), JSON.stringify(sealEntries(key, written as never)));

    // Another entry changes; `b` gets another kind, `d` the kind it shows here, `c` a new value.
    updateVault(dir, {
      set: { other: "another-secret-0002", b: "value-of-b-0001", c: "a-new-value-0003", d: "value-of-d-0001" }, del: [],
      meta: { b: { kind: "token" }, d: { kind: "other" } },
    });
    const now = stored(dir, key);
    expect(now.a).toEqual(written.a);
    expect(Object.keys(now.a!)).toEqual(["ref", "label", "kind", "source", "addedAt", "updatedAt", "value", "scope", "last4"]);
    expect(now.d).toEqual(written.d);
    expect(now.b).toMatchObject({ kind: "token", source: "synced", scope: foreign.scope });
    expect(now.c).toMatchObject({ kind: "other", source: "migrated-settings" });
    expect(now.c).not.toHaveProperty("scope");
    // What the UI and a backup get is what this build reads.
    const read = readVault(dir).entries.a!;
    expect(metaOf(read)).toEqual({ ref: "a", label: "a", kind: "other", source: "migrated-settings", addedAt: 1, updatedAt: 1, last4: "0001" });
    expect(asRead(read)).toEqual({ ...metaOf(read), value: "value-of-a-0001" });
    // A write that changes nothing writes nothing.
    const before = readFileSync(join(dir, SECRETS_FILE), "utf8");
    updateVault(dir, { set: { a: "value-of-a-0001" }, del: [] });
    expect(readFileSync(join(dir, SECRETS_FILE), "utf8")).toBe(before);
  });

  test("a writer whose lock was taken over writes nothing over the newer vault", () => {
    const dir = scratch();
    const key = randomBytes(32);
    useStore(fakeStore(key));
    put(dir, { "key:A": "first-value-0001" });
    const lock = join(dir, "secrets.lock");
    const newer = JSON.stringify(sealSecrets(key, { "key:A": "first-value-0001", "key:B": "theirs-value-0002" }));
    // This writer stands still after it has read the vault. Another engine takes its lock over and writes.
    expect(() => mutateVault(dir, () => {
      writeFileSync(lock, JSON.stringify({ pid: process.pid, token: "another-engine", ts: Date.now() }));
      writeFileSync(join(dir, SECRETS_FILE), newer);
      return { set: { "key:C": "late-value-0003" }, del: [] };
    })).toThrow(/no longer held by this writer, nothing was written/);
    expect(readFileSync(join(dir, SECRETS_FILE), "utf8")).toBe(newer);
    expect(JSON.parse(readFileSync(lock, "utf8")).token).toBe("another-engine"); // and their lock stays
    expect(readdirSync(dir).filter((f) => f.endsWith(".tmp"))).toEqual([]);
  });
});

describe("master key creation race", () => {
  test("two processes creating the master key at once agree on one key, created once", async () => {
    const dir = scratch();
    const mod = pathToFileURL(join(import.meta.dir, "engine_vault.ts")).href;
    // A file-backed fake store whose create() is slow, so both racers are inside ensureMasterKey together.
    const code = `
      import { ensureMasterKey } from ${JSON.stringify(mod)};
      import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
      import { createHash } from "node:crypto";
      import { join } from "node:path";
      const dir = process.env.RACE_DIR;
      const p = join(dir, "fake-master.bin");
      let creates = 0;
      const store = {
        kind: "dpapi",
        read: () => existsSync(p) ? readFileSync(p) : { missing: "absent" },
        create: (k) => { creates++; Bun.sleepSync(300); const t = p + "." + process.pid; writeFileSync(t, k); renameSync(t, p); return true; },
      };
      mkdirSync(dir, { recursive: true });
      while (Date.now() < Number(process.env.RACE_AT)) Bun.sleepSync(1);
      const key = ensureMasterKey(store, dir);
      console.log(JSON.stringify({ kid: Buffer.isBuffer(key) ? createHash("sha256").update(key).digest("hex") : key, creates }));
    `;
    const env = { ...process.env, RACE_DIR: dir, RACE_AT: String(Date.now() + 1500) };
    const procs = [0, 1].map(() => Bun.spawn([process.execPath, "-e", code], { env, stdout: "pipe", stderr: "pipe" }));
    const outs = await Promise.all(procs.map(async (p) => {
      const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
      await p.exited;
      if (!out.trim()) throw new Error(`racer printed nothing: ${err.slice(0, 400)}`);
      return JSON.parse(out.trim()) as { kid: unknown; creates: number };
    }));
    expect(typeof outs[0]!.kid).toBe("string");
    expect(outs[0]!.kid).toBe(outs[1]!.kid);
    expect(outs[0]!.creates + outs[1]!.creates).toBe(1);
    expect(existsSync(join(dir, "master.lock"))).toBe(false);
  }, 30_000);
});

describe("real OS backend", () => {
  test.skipIf(process.platform !== "win32")("DPAPI protects and unprotects through bun:ffi", () => {
    const api = dpapi();
    expect(api).not.toBeNull();
    const secret = randomBytes(32);
    const blob = api!.protect(secret);
    expect(blob).not.toBeNull();
    expect(blob!.length).toBeGreaterThan(secret.length);
    expect(blob!.includes(secret)).toBe(false);
    expect(api!.unprotect(blob!)!.equals(secret)).toBe(true);
    const bad = Buffer.from(blob!);
    bad[bad.length - 1] = bad[bad.length - 1]! ^ 0xff;
    expect(api!.unprotect(bad)).toBeNull();
  });

  test.skipIf(process.platform !== "win32")("the DPAPI-backed vault round-trips and keeps only ciphertext on disk", () => {
    const dir = scratch();
    put(dir, MAP);
    expect(existsSync(join(dir, "master.dpapi"))).toBe(true);
    expect(readVault(dir).secrets).toEqual(MAP);
    expect(vaultStatus(dir)).toEqual({ custody: "dpapi", state: "ok" });
    for (const f of readdirSync(dir)) expect(readFileSync(join(dir, f), "utf8")).not.toContain("ROUNDTRIP");
  });
});

describe("a keyring that does not store a new key", () => {
  const leftLocks = (dir: string): string[] => readdirSync(dir).filter((n) => n.endsWith(".lock"));
  /** The engine's start: the keyring is read in the background, and it has said that there is no key yet. */
  async function started(store: OsKeyStore): Promise<string> {
    const dir = scratch();
    useStore(store);
    readKeyringInBackground(() => {});
    vaultStatus(dir);
    expect(await keyringAnswered(dir, 1000)).toBe(true);
    return dir;
  }
  /** Reads as GET /api/jobs makes them, and how long the slowest one took. */
  function reads(dir: string, n = 5): { keys: (Buffer | null)[]; slowestMs: number } {
    const keys: (Buffer | null)[] = [];
    let slowestMs = 0;
    for (let i = 0; i < n; i++) { const t = performance.now(); keys.push(vaultDerivedKey(dir, "jobs")); slowestMs = Math.max(slowestMs, performance.now() - t); }
    return { keys, slowestMs };
  }

  test("a store that never answers is asked once, and no read waits for it", async () => {
    const base = fakeStore();
    const never = Promise.withResolvers<boolean>();
    let later = 0;
    const dir = await started({ ...base, readLater: async () => base.read(), create: (k) => base.create(k), createLater: () => { later++; return never.promise; } });
    const during = reads(dir);
    expect(during.keys.every((k) => k === null)).toBe(true);
    expect(during.slowestMs).toBeLessThan(100);
    expect([later, base.creates]).toEqual([1, 0]);
    expect(() => put(dir, MAP)).toThrow(/has not answered yet/); // a save says so and can be made again
    never.resolve(false); // its limit
    await Bun.sleep(0);
    const after = reads(dir);
    expect(after.keys.every((k) => k === null)).toBe(true);
    expect(after.slowestMs).toBeLessThan(100);
    expect([later, base.creates]).toEqual([1, 0]);
    expect(leftLocks(dir)).toEqual([]);
    // The user saves a key: that asks again, and what the reads need is there.
    put(dir, MAP);
    expect(base.creates).toBe(1);
    expect(Buffer.isBuffer(vaultDerivedKey(dir, "jobs"))).toBe(true);
  });

  test("a store that answers later: the reads get the key once it is there, made once", async () => {
    const base = fakeStore();
    const answer = Promise.withResolvers<void>();
    let later = 0;
    const dir = await started({ ...base, readLater: async () => base.read(), create: (k) => base.create(k), createLater: async (k) => { later++; await answer.promise; return base.create(k); } });
    expect(reads(dir).keys.every((k) => k === null)).toBe(true);
    expect(leftLocks(dir).sort()).toEqual(["master.lock", "secrets.lock"]); // no other engine makes a key meanwhile
    answer.resolve();
    await Bun.sleep(0);
    const [one, two] = reads(dir, 2).keys;
    expect(Buffer.isBuffer(one) && one.equals(two!)).toBe(true);
    expect([later, base.creates]).toEqual([1, 1]);
    expect(leftLocks(dir)).toEqual([]);
  });

  test("a read does not wait for the lock of another engine that is making the key", async () => {
    const base = fakeStore();
    const dir = await started({ ...base, readLater: async () => base.read(), create: (k) => base.create(k), createLater: async (k) => base.create(k) });
    const lock = join(dir, "secrets.lock");
    mkdirSync(dir, { recursive: true });
    writeFileSync(lock, JSON.stringify({ pid: process.pid, token: "another-engine", ts: Date.now() }));
    const during = reads(dir);
    expect(during.keys.every((k) => k === null)).toBe(true);
    expect(during.slowestMs).toBeLessThan(100);
    expect(base.creates).toBe(0);
    rmSync(lock);
    expect(vaultDerivedKey(dir, "jobs")).toBeNull(); // starts making the key
    await Bun.sleep(0);
    expect(Buffer.isBuffer(vaultDerivedKey(dir, "jobs"))).toBe(true);
    expect(base.creates).toBe(1);
    // A key that is there is read while another engine holds the lock for a save.
    writeFileSync(lock, JSON.stringify({ pid: process.pid, token: "another-engine", ts: Date.now() }));
    const saved = reads(dir);
    expect(saved.keys.every((k) => Buffer.isBuffer(k))).toBe(true);
    expect(saved.slowestMs).toBeLessThan(100);
    rmSync(lock);
  });

  test("without the background a refused key is not asked for again by a read", () => {
    const base = fakeStore();
    let asked = 0;
    const dir = scratch();
    useStore({ ...base, create: () => { asked++; return false; } });
    expect(reads(dir).keys.every((k) => k === null)).toBe(true);
    expect(asked).toBe(1);
    expect(() => put(dir, MAP)).toThrow(/refused to store/);
    expect(asked).toBe(2);
  });

  // The real libsecret store with a stand-in for its tool on PATH: the key reaches the tool on stdin and never on argv.
  test.skipIf(process.platform !== "linux")("the real store hands the key to its tool in the background", async () => {
    const bin = mkdtempSync(join(tmpdir(), "lucid-vault-tool-"));
    dirs.push(bin);
    const kept = join(bin, "kept"), argv = join(bin, "argv");
    writeFileSync(join(bin, "secret-tool"), `#!/bin/sh\necho "$@" >> "${argv}"\ncase "$1" in\n  store) cat > "${kept}" ;;\n  lookup) [ -f "${kept}" ] && cat "${kept}" || exit 1 ;;\n  search) exit 0 ;;\nesac\n`, { mode: 0o755 });
    const path = process.env.PATH;
    process.env.PATH = `${bin}:${path}`;
    try {
      const dir = scratch();
      _setVaultBackendForTest(null);
      readKeyringInBackground(() => {});
      vaultStatus(dir);
      expect(await keyringAnswered(dir, 5000)).toBe(true);
      expect(vaultDerivedKey(dir, "jobs")).toBeNull();
      for (let i = 0; i < 100 && !existsSync(kept); i++) await Bun.sleep(20);
      await Bun.sleep(50);
      const key = vaultDerivedKey(dir, "jobs");
      expect(Buffer.isBuffer(key)).toBe(true);
      const stored = readFileSync(kept, "utf8");
      expect(Buffer.from(stored, "base64")).toHaveLength(32);
      expect(readFileSync(argv, "utf8")).not.toContain(stored);
      expect(readFileSync(argv, "utf8").split("\n").filter((l) => l.startsWith("store "))).toHaveLength(1);
      expect(leftLocks(dir)).toEqual([]);
    } finally { process.env.PATH = path; }
  });

  test.skipIf(process.platform !== "linux")("only a machine without a Secret Service has no key store", () => {
    const bin = mkdtempSync(join(tmpdir(), "lucid-vault-tool-"));
    dirs.push(bin);
    const path = process.env.PATH;
    const state = (script: string | null) => {
      rmSync(join(bin, "secret-tool"), { force: true });
      if (script) writeFileSync(join(bin, "secret-tool"), `#!/bin/sh\n${script}\n`, { mode: 0o755 });
      _setVaultBackendForTest(null);
      return vaultStatus(scratch()).state;
    };
    process.env.PATH = bin;
    try {
      expect(state(null)).toBe("unavailable");
      for (const said of ["Cannot autolaunch D-Bus without X11 $DISPLAY", "Could not connect: No such file or directory", "The name org.freedesktop.secrets was not provided by any .service files"]) {
        expect(state(`[ "$LC_ALL" = C ] && echo 'secret-tool: ${said}' >&2; exit 1`)).toBe("unavailable");
      }
      expect(state("echo 'Cannot create an item in a locked collection' >&2; exit 1")).toBe("unreadable");
      expect(state(`[ "$1" = search ] && exit 3; exit 1`)).toBe("unreadable");
      expect(state("exit 0")).toBe("unreadable");
    } finally { process.env.PATH = path; }
  });

  test("no key is made in the background over sealed data", async () => {
    const base = fakeStore();
    let later = 0;
    const dir = await started({ ...base, readLater: async () => base.read(), create: (k) => base.create(k), createLater: async () => { later++; return true; } });
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, `${SECRETS_FILE}.unreadable-1`), "{}");
    expect(reads(dir).keys.every((k) => k === null)).toBe(true);
    expect(later).toBe(0);
    expect(leftLocks(dir)).toEqual([]);
  });
});

describe("a keyring that is slow to answer", () => {
  const SLOW: MasterMiss = { missing: "unreadable", slow: true, detail: "The keyring has not answered yet" };

  test("the vault reads as unreadable, and a write says why it was not done", () => {
    const dir = scratch();
    const store = fakeStore(null, SLOW);
    useStore(store);
    expect(vaultStatus(dir)).toMatchObject({ state: "unreadable", detail: SLOW.detail });
    expect(() => put(dir, MAP)).toThrow(/has not answered yet/);
    expect(vaultDerivedKey(dir, "x")).toBeNull();
    expect(store.creates).toBe(0);
    expect(existsSync(join(dir, SECRETS_FILE))).toBe(false);
  });

  test("in the background: a key that does not open the vault is asked for once more, and then the reason is given", async () => {
    const dir = scratch();
    useStore(fakeStore(randomBytes(32)));
    put(dir, MAP);
    const other = fakeStore(randomBytes(32));
    let asked = 0;
    _setVaultBackendForTest(() => ({ ...other, readLater: async () => { asked++; return other.read(); } }));
    readKeyringInBackground((d) => { readVault(d); }); // as the engine does with its settings
    readVault(dir);
    await Bun.sleep(50);
    expect(asked).toBe(2);
    expect(readVault(dir).problem).toMatch(/could not be decrypted/);
  });

  test("in the background: silent, given up on, asked again, and found", async () => {
    const dir = scratch();
    const key = randomBytes(32);
    const first = fakeStore(key);
    useStore(first);
    put(dir, MAP);
    const answers: PromiseWithResolvers<MasterRead>[] = [];
    let held = 0;
    _setVaultBackendForTest(() => ({ ...first, read: () => { held++; return Buffer.from(key); }, readLater: () => { const a = Promise.withResolvers<MasterRead>(); answers.push(a); return a.promise; } }));
    const found: string[] = [];
    readKeyringInBackground((d) => found.push(d));
    expect(readVault(dir)).toMatchObject({ exists: true, secrets: {}, problem: "The keyring has not answered yet" });
    expect(() => put(dir, {}, ["mcp:docs"])).toThrow(/has not answered yet/);
    expect(await keyringAnswered(dir, 20)).toBe(false);
    expect(answers).toHaveLength(1);
    answers[0]!.resolve(SLOW);
    await Bun.sleep(0);
    const again = keyringAnswered(dir, 5000);
    expect(answers).toHaveLength(2);
    answers[1]!.resolve(Buffer.from(key));
    expect(await again).toBe(true);
    expect(found).toEqual([dir]);
    expect(held).toBe(0);
    expect(readVault(dir).secrets).toEqual(MAP);
    put(dir, {}, ["mcp:docs"]);
    expect(readVault(dir).secrets).toEqual({ "key:OPENAI_API_KEY": MAP["key:OPENAI_API_KEY"] });
  });
});
