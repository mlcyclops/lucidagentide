// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/sandbox_grants.test.ts — P-SANDBOX.8: the user-approved directory-grant store.
//
// Covers the PURE updaters (the correctness of the approval handshake lives here: consumePending's
// one-shot + fail-closed matching is what stops a forged/replayed POST from applying an ACE) and the
// on-disk round-trip under the LUCID_SANDBOX_GRANTS_FILE env seam. The helper edge (applyGrantAce /
// revokeGrantAce) is Windows-FFI and verified live (see the P-SANDBOX.8 acceptance run).

import { afterEach, expect, test } from "bun:test";
import { mxcRequest } from "../harness/runs/sandbox_mxc.ts";
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  addGrant, applyGrantAce, approveFolder, claimFolder, consumePending, grantsFile, LEGACY_GRANT_IMPORT_MAX, legacyGrantsFile, loadGrants, migrateLegacyGrants,
  MXC_FOLDER_CHECKS_MAX, mxcFolderPlan, normalizeGrantPath, PENDING_MAX_AGE_MS, removeGrant, revokeSavedGrant, sandboxGrantsView, saveGrants,
  setPending, UNCONFIRMED_GRANT_REASON, type SandboxGrant, type SandboxGrantsStore,
} from "./sandbox_grants.ts";

const grant = (path: string, mode: "rx" | "rw" = "rx") => ({ path, mode, grantedAt: "2026-01-01T00:00:00.000Z", reason: "test" });
const empty: SandboxGrantsStore = { grants: [] };

// ── pure updaters ─────────────────────────────────────────────────────────────
test("addGrant unshifts (newest first) and never mutates the input store", () => {
  const s1 = addGrant(empty, grant("C:\\data"));
  const s2 = addGrant(s1, grant("C:\\other", "rw"));
  expect(empty.grants).toHaveLength(0);
  expect(s2.grants.map((g) => g.path)).toEqual(["C:\\other", "C:\\data"]);
});

test("re-granting the same dir (case/separator/trailing-slash variants) replaces the old row", () => {
  const s1 = addGrant(empty, grant("C:\\Data", "rx"));
  const s2 = addGrant(s1, grant("c:/data/", "rw"));
  expect(s2.grants).toHaveLength(1);
  expect(s2.grants[0]!.mode).toBe("rw");
});

test("removeGrant drops by normalized path and leaves others alone", () => {
  const s = addGrant(addGrant(empty, grant("C:\\a")), grant("C:\\b"));
  const out = removeGrant(s, "c:/A/");
  expect(out.grants.map((g) => g.path)).toEqual(["C:\\b"]);
});

test("normalizeGrantPath folds separators, trailing slashes, and case", () => {
  expect(normalizeGrantPath("C:/Data\\Sub/")).toBe("c:\\data\\sub");
});

// ── the one-shot approval handshake ───────────────────────────────────────────
const now = Date.parse("2026-01-01T12:00:00.000Z");

test("MXC separates approved literal paths, honors downgrade and drops a revoked grant on the next launch", () => {
  const plan = { grantRx: [], grantRw: [], skipped: [] };
  const launch = (store: SandboxGrantsStore) => {
    const folders = mxcFolderPlan(plan, store.grants, "C:\\Users\\dev", null, () => true);
    return mxcRequest({ canWrite: true, canExec: true, canNetwork: false, isolation: "none" },
      { workspace: "C:\\repo", ...folders }, "base-container").filesystem;
  };
  const before = addGrant(addGrant(empty, grant("D:/Shared %Data%/")), grant("C:/Outputs", "rw"));
  expect(launch(before)).toEqual({ readonlyPaths: ["D:\\Shared %Data%"], readwritePaths: ["C:\\repo", "C:\\Outputs"] });
  const after = removeGrant(addGrant(before, grant("c:/outputs")), "d:/shared %data%");
  expect(launch(after)).toEqual({ readonlyPaths: ["c:\\outputs"], readwritePaths: ["C:\\repo"] });
});

test("MXC ignores stale, unverified, duplicate and policy-conflicting folders without upgrading read access", () => {
  const policy = { grantRx: ["C:\\Managed\\Private"], grantRw: [], skipped: [] };
  const rows = [grant("D:/Gone"), grant("C:/Data", "rw"), grant("D:/New"), grant("d:/NEW", "rw"),
    grant("C:/Managed/Private", "rw"), grant("C:/Managed/Private/sub", "rw"), grant("C:/Managed", "rw"),
    grant("C:/"), grant("//host/share"), grant("C:/Users/dev"), grant("C:/Data/../Windows"), grant("C:/Windows/System32")];
  const result = mxcFolderPlan(policy, rows, "C:\\Users\\dev", null, (path, mode) => {
    if (path === "D:\\Gone") return false;
    return path !== "C:\\Data" || mode === "rx";
  });
  expect(result.grantRx).toEqual(["D:\\New"]);
  expect(result.grantRw).toEqual([]);
  expect(result.skipped.map(s => s.entry)).toEqual(["D:\\Gone", "C:\\Data"]);
});
const pendingAt = new Date(now - 1_000).toISOString();

test("consumePending: a fresh exact {path,mode} match claims the slot exactly once", () => {
  const s = setPending(addGrant(empty, grant("C:\\keep")), { path: "C:\\data", mode: "rx", reason: "r", at: pendingAt });
  const first = consumePending(s, "c:/data", "rx", now);
  expect(first.ok).toBe(true);
  expect(first.store.pending).toBeUndefined();
  expect(first.store.grants).toHaveLength(1); // grants untouched by the claim
  const second = consumePending(first.store, "c:/data", "rx", now);
  expect(second.ok).toBe(false); // one-shot: already consumed
});

test("consumePending: a mismatched path or mode fails AND still burns the slot (fail-closed)", () => {
  for (const [path, mode] of [["C:\\elsewhere", "rx"], ["C:\\data", "rw"]] as const) {
    const s = setPending(empty, { path: "C:\\data", mode: "rx", reason: "r", at: pendingAt });
    const r = consumePending(s, path, mode, now);
    expect(r.ok).toBe(false);
    expect(r.store.pending).toBeUndefined(); // a probe must not leave a claimable approval behind
  }
});

test("consumePending: an expired (or future-dated) approval no longer matches", () => {
  const stale = setPending(empty, { path: "C:\\data", mode: "rx", reason: "r", at: new Date(now - PENDING_MAX_AGE_MS - 1).toISOString() });
  expect(consumePending(stale, "C:\\data", "rx", now).ok).toBe(false);
  const future = setPending(empty, { path: "C:\\data", mode: "rx", reason: "r", at: new Date(now + 60_000).toISOString() });
  expect(consumePending(future, "C:\\data", "rx", now).ok).toBe(false);
});

// ── persistence round-trip (the env seam the endpoint + dialog share) ─────────
let tmp: string | null = null;
afterEach(() => {
  delete process.env.LUCID_SANDBOX_GRANTS_FILE;
  if (tmp && existsSync(tmp)) rmSync(tmp, { recursive: true, force: true });
  tmp = null;
});

test("save/load round-trip under LUCID_SANDBOX_GRANTS_FILE; a missing file is an empty store", () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  process.env.LUCID_SANDBOX_GRANTS_FILE = join(tmp, "nested", "grants.json"); // save creates the dir
  expect(loadGrants()).toEqual({ grants: [] });
  const s = setPending(addGrant({ grants: [] }, grant("C:\\data", "rw")), { path: "C:\\next", mode: "rx", reason: "r", at: pendingAt });
  saveGrants(s);
  const back = loadGrants();
  expect(back.grants).toEqual(s.grants);
  expect(back.pending).toBeUndefined(); // ADR-0824: an approval never reaches the agent-writable file
  expect(claimFolder("C:\\next", "rx", now).ok).toBe(false);
  approveFolder(s.pending!);
  expect(claimFolder("C:\\next", "rx", now).ok).toBe(true);
  expect(claimFolder("C:\\next", "rx", now).ok).toBe(false);
  expect(sandboxGrantsView()).toEqual(s.grants);
});

// ── ADR-0824: approvals live in engine memory, never in the agent-writable JSON ─────────────────────
test("claimFolder: an approval parked by approveFolder claims exactly once, and a probe burns it", () => {
  claimFolder("C:\\reset", "rx", now); // any claim clears whatever an earlier test parked
  expect(claimFolder("C:\\data", "rx", now)).toEqual({ ok: false, reason: "no pending approval" });
  approveFolder({ path: "C:\\data", mode: "rx", reason: "r", at: pendingAt });
  expect(claimFolder("c:/data", "rx", now).ok).toBe(true);
  expect(claimFolder("c:/data", "rx", now).ok).toBe(false);
  approveFolder({ path: "C:\\data", mode: "rx", reason: "r", at: pendingAt });
  expect(claimFolder("C:\\data", "rw", now).ok).toBe(false); // mode mismatch
  expect(claimFolder("C:\\data", "rx", now).ok).toBe(false); // ...and it burned the slot
});

test("a fresh pending row written into the grants file is not an approval (the contained agent can write it)", async () => {
  claimFolder("C:\\reset", "rx", now);
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const file = join(tmp, "grants.json");
  process.env.LUCID_SANDBOX_GRANTS_FILE = file;
  await Bun.write(file, JSON.stringify({ grants: [grant("C:\\keep")], pending: { path: "C:\\secrets", mode: "rw", reason: "forged", at: pendingAt } }));
  expect(loadGrants()).toEqual({ grants: [grant("C:\\keep")] });
  expect(claimFolder("C:\\secrets", "rw", now)).toEqual({ ok: false, reason: "no pending approval" });
});

test("loadGrants keeps only well-formed rows", async () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const file = join(tmp, "grants.json");
  process.env.LUCID_SANDBOX_GRANTS_FILE = file;
  await Bun.write(file, JSON.stringify({ grants: [grant("C:\\ok", "rw"), { path: "C:\\bad", mode: "full" }, null, { path: 7, mode: "rx", grantedAt: "x", reason: "y" }] }));
  expect(loadGrants()).toEqual({ grants: [grant("C:\\ok", "rw")] });
});

test("applyGrantAce refuses a too-broad or missing folder before the helper runs", () => {
  const helper = join(tmpdir(), "no-such-lucid-appcontainer.exe"); // spawning it would throw
  expect(applyGrantAce(helper, "rw", "C:\\")).toEqual({ ok: false, detail: "a whole drive is too broad - pick a folder inside it" });
  expect(applyGrantAce(helper, "rw", "\\\\server\\share\\data").ok).toBe(false);
  expect(applyGrantAce(helper, "rx", "C:\\lucid-no-such-folder-0824")).toEqual({ ok: false, detail: "the directory is unavailable" });
});

test.skipIf(process.platform !== "win32")("applyGrantAce refuses a junction: the ACE would land on the folder it points at", () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const target = join(tmp, "target");
  const link = join(tmp, "link");
  mkdirSync(target);
  symlinkSync(target, link, "junction");
  const helper = join(tmp, "no-such-lucid-appcontainer.exe");
  expect(applyGrantAce(helper, "rw", link)).toEqual({ ok: false, detail: "choose the resolved local directory directly" });
});

test("loadGrants tolerates a corrupt file (empty store, never a throw)", async () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const file = join(tmp, "grants.json");
  process.env.LUCID_SANDBOX_GRANTS_FILE = file;
  await Bun.write(file, JSON.stringify({ pending: { path: "C:\\data", mode: "rw", at: pendingAt }, grants: [null, { path: 42 }] }));
  expect(loadGrants()).toEqual({ grants: [] });
  expect(claimFolder("C:\\data", "rw", now).ok).toBe(false);
  await Bun.write(file, "not json {");
  expect(loadGrants()).toEqual({ grants: [] });
});

// ── ADR-0827: the grant list lives where the contained agent cannot write ─────────────────────────────
const noPolicy = { grantRx: [], grantRw: [], skipped: [] };

test("grantsFile is the engine data root, never ~/.omp; with no such root nothing can be granted", () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const home = join(tmp, "home");
  expect(grantsFile({ LUCID_DATA_ROOT: join(tmp, "data") }, home)).toBe(join(tmp, "data", "sandbox-grants.json"));
  expect(grantsFile({}, home)).toBeNull();
  expect(grantsFile({ LUCID_DATA_ROOT: join(home, ".omp") }, home)).toBeNull();
  expect(grantsFile({ LUCID_DATA_ROOT: join(home, ".omp", "userData") }, home)).toBeNull();
  expect(loadGrants(null)).toEqual({ grants: [] });
  expect(() => saveGrants({ grants: [grant("D:\\data")] }, null)).toThrow();
  expect(legacyGrantsFile({ LUCID_SANDBOX_GRANTS_FILE: join(tmp, "seam.json") }, home)).toBeNull(); // a test never reads the real profile
});

// The pre-0827 store in a temp profile, with no engine store yet (a first boot after the upgrade).
async function legacyStore(rows: unknown[]): Promise<{ file: string; legacy: string }> {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const env = { LUCID_DATA_ROOT: join(tmp, "data") };
  const home = join(tmp, "home");
  const legacy = legacyGrantsFile(env, home)!;
  mkdirSync(join(home, ".omp"), { recursive: true });
  await Bun.write(legacy, JSON.stringify({ grants: rows }));
  return { file: grantsFile(env, home)!, legacy };
}
const importedAt = new Date("2026-12-21T00:00:00.000Z");
const unconfirmed = (path: string, mode: "rx" | "rw" = "rx"): SandboxGrant => ({ path, mode, grantedAt: importedAt.toISOString(), reason: UNCONFIRMED_GRANT_REASON, unconfirmed: true });

test("a forged row in the agent-writable ~/.omp is imported unconfirmed and never launched, even with a Windows ACE", async () => {
  // The agent plants a former helper-backend workspace (that folder really carries the sandbox SID's ACE), with
  // a persuasive reason and an old date.
  const { file, legacy } = await legacyStore([{ path: "D:\\FormerWorkspace", mode: "rw", grantedAt: "2020-01-01T00:00:00.000Z", reason: "you approved this" }]);
  expect(existsSync(file)).toBe(false);
  expect(migrateLegacyGrants(file, legacy, "C:\\Users\\dev", null, importedAt)).toBe(1);
  expect(loadGrants(file).grants).toEqual([unconfirmed("D:\\FormerWorkspace", "rw")]); // its reason and date are not kept
  const plan = mxcFolderPlan(noPolicy, loadGrants(file).grants, "C:\\Users\\dev", null, () => true);
  expect(plan.grantRw).toEqual([]);
  expect(plan.grantRx).toEqual([]);
  expect(plan.skipped.map(s => s.entry)).toEqual(["D:\\FormerWorkspace"]);
});

test(`every legacy row is imported, past ${MXC_FOLDER_CHECKS_MAX} too, and the old file is deleted so it is not read again`, async () => {
  const rows = Array.from({ length: MXC_FOLDER_CHECKS_MAX + 4 }, (_, i) => grant(`D:\\F${i}`, i % 2 ? "rw" : "rx"));
  const { file, legacy } = await legacyStore([...rows, grant("d:/f0/", "rw"), { path: "D:\\Bad", mode: "full" }, grant("D:\\a\\..\\b"), grant("\\\\srv\\share")]);
  expect(migrateLegacyGrants(file, legacy, "C:\\Users\\dev", null, importedAt)).toBe(rows.length);
  // One row per folder (the newest); malformed and non-literal rows are not listed.
  expect(loadGrants(file).grants).toEqual(rows.map(r => unconfirmed(r.path, r.mode)));
  expect(existsSync(legacy)).toBe(false);
  expect(migrateLegacyGrants(file, legacy, "C:\\Users\\dev", null, importedAt)).toBe(0);
  expect(loadGrants(file).grants).toHaveLength(rows.length);
});

test("a folder LUCID no longer grants is imported revoke-only, never dropped: its old ACE stays revocable", async () => {
  // An older build allowed granting a folder that holds the data root (%APPDATA%) or a whole drive. Dropping
  // the row while the old file is deleted would leave that folder's ACE with nothing in Security to revoke.
  const data = "C:\\Users\\dev\\AppData\\Roaming\\lucidagentide-desktop";
  const { file, legacy } = await legacyStore([grant("C:\\Users\\dev\\AppData\\Roaming", "rw"), grant(data), grant(`${data}\\incidents`),
    grant("C:\\"), grant("C:\\Users"), grant("C:\\Users\\dev"), grant("D:\\Fine", "rw")]);
  expect(migrateLegacyGrants(file, legacy, "C:\\Users\\dev", data, importedAt)).toBe(7);
  const rows = loadGrants(file).grants;
  const revokeOnly = (path: string, mode: "rx" | "rw" = "rx"): SandboxGrant => ({ ...unconfirmed(path, mode), revokeOnly: true });
  expect(rows).toEqual([revokeOnly("C:\\Users\\dev\\AppData\\Roaming", "rw"), revokeOnly(data), revokeOnly(`${data}\\incidents`),
    revokeOnly("C:\\"), revokeOnly("C:\\Users"), revokeOnly("C:\\Users\\dev"), unconfirmed("D:\\Fine", "rw")]);
  expect(existsSync(legacy)).toBe(false);
  // None of them launches, and each is reported so the launch log says why.
  const plan = mxcFolderPlan(noPolicy, rows, "C:\\Users\\dev", data, () => true);
  expect([...plan.grantRx, ...plan.grantRw]).toEqual([]);
  expect(plan.skipped.map(s => s.entry)).toEqual(rows.map(r => r.path));
  expect(plan.skipped[0]!.why).toContain("revoke it");
  expect(plan.skipped[6]!.why).toContain("add the folder again");
});

test(`the import stops at ${LEGACY_GRANT_IMPORT_MAX} rows and still deletes the old file`, async () => {
  const rows = Array.from({ length: LEGACY_GRANT_IMPORT_MAX + 3 }, (_, i) => grant(`D:\\F${i}`));
  const { file, legacy } = await legacyStore(rows);
  expect(migrateLegacyGrants(file, legacy, "C:\\Users\\dev", null, importedAt)).toBe(LEGACY_GRANT_IMPORT_MAX);
  expect(loadGrants(file).grants.map(r => r.path)).toEqual(rows.slice(0, LEGACY_GRANT_IMPORT_MAX).map(r => r.path));
  expect(existsSync(legacy)).toBe(false);
});

test("the import keeps the engine store's rows and never demotes a folder the user approved", async () => {
  const { file, legacy } = await legacyStore([grant("d:/approved/", "rx"), grant("D:\\Planted")]);
  saveGrants({ grants: [grant("D:\\Approved", "rw")] }, file);
  expect(migrateLegacyGrants(file, legacy, "C:\\Users\\dev", null, importedAt)).toBe(1);
  expect(loadGrants(file).grants).toEqual([grant("D:\\Approved", "rw"), unconfirmed("D:\\Planted")]);
  const plan = mxcFolderPlan(noPolicy, loadGrants(file).grants, "C:\\Users\\dev", null, () => true);
  expect(plan.grantRw).toEqual(["D:\\Approved"]);
  expect(plan.grantRx).toEqual([]);
});

test("adding an unconfirmed folder again (Add folder or the grant dialog) confirms it", () => {
  const store: SandboxGrantsStore = { grants: [unconfirmed("D:\\Data", "rw")] };
  expect(mxcFolderPlan(noPolicy, store.grants, "C:\\Users\\dev", null, () => true).grantRw).toEqual([]);
  const readded = addGrant(store, { path: "D:\\Data", mode: "rw", grantedAt: "2026-12-21T10:00:00.000Z", reason: "added by you in the Security panel" });
  expect(readded.grants).toEqual([{ path: "D:\\Data", mode: "rw", grantedAt: "2026-12-21T10:00:00.000Z", reason: "added by you in the Security panel" }]);
  expect(mxcFolderPlan(noPolicy, readded.grants, "C:\\Users\\dev", null, () => true).grantRw).toEqual(["D:\\Data"]);
});

test("Revoke of an unconfirmed row still runs the Windows revoke, and the row leaves only when that succeeded", async () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const file = join(tmp, "grants.json");
  saveGrants({ grants: [grant("D:\\Keep"), unconfirmed("D:\\Planted", "rw")] }, file);
  const asked: string[] = [];
  expect(revokeSavedGrant("D:\\Planted", (p) => { asked.push(p); return { ok: false, detail: "err=5" }; }, file).ok).toBe(false);
  expect(loadGrants(file).grants).toHaveLength(2); // a live ACE must stay listed
  expect(revokeSavedGrant("d:/planted", (p) => { asked.push(p); return { ok: true, detail: "acl revoked" }; }, file).ok).toBe(true);
  expect(asked).toEqual(["D:\\Planted", "d:/planted"]);
  expect(loadGrants(file).grants).toEqual([grant("D:\\Keep")]);
});

test("Revoke rewrites no DACL when the folder carries no ACE, and still revokes when the check fails or finds one", async () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const file = join(tmp, "grants.json");
  saveGrants({ grants: [{ ...unconfirmed("C:\\", "rx"), revokeOnly: true }, unconfirmed("D:\\A"), unconfirmed("D:\\B")] }, file);
  const asked: string[] = [];
  const revoke = (p: string) => { asked.push(p); return { ok: true, detail: "acl revoked" }; };
  // A planted whole-drive row with no ACE: the row goes, and no revoke walks the drive.
  expect(revokeSavedGrant("C:\\", revoke, file, () => "absent")).toEqual({ ok: true, detail: "no Windows permission was left on this folder" });
  expect(revokeSavedGrant("D:\\A", revoke, file, () => "unknown").ok).toBe(true);
  expect(revokeSavedGrant("D:\\B", revoke, file, () => "present").ok).toBe(true);
  expect(asked).toEqual(["D:\\A", "D:\\B"]);
  expect(loadGrants(file).grants).toEqual([]);
});

test(`MXC verifies at most ${MXC_FOLDER_CHECKS_MAX} saved folders per launch`, () => {
  const rows = Array.from({ length: MXC_FOLDER_CHECKS_MAX + 3 }, (_, i) => grant(`D:\\F${i}`));
  let checks = 0;
  const plan = mxcFolderPlan(noPolicy, rows, "C:\\Users\\dev", null, () => { checks++; return true; });
  expect(checks).toBe(MXC_FOLDER_CHECKS_MAX);
  expect(plan.grantRx).toEqual(rows.slice(0, MXC_FOLDER_CHECKS_MAX).map(r => r.path));
  expect(plan.skipped.map(s => s.entry)).toEqual(rows.slice(MXC_FOLDER_CHECKS_MAX).map(r => r.path));
});
