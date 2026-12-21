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
  addGrant, applyGrantAce, approveFolder, claimFolder, consumePending, grantsFile, legacyGrantsFile, loadGrants, migrateLegacyGrants,
  MXC_FOLDER_CHECKS_MAX, mxcFolderPlan, normalizeGrantPath, PENDING_MAX_AGE_MS, removeGrant, sandboxGrantsView, saveGrants, setPending,
  type SandboxGrantsStore,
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
    const folders = mxcFolderPlan(plan, store.grants, "C:\\Users\\dev", () => true);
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
  const result = mxcFolderPlan(policy, rows, "C:\\Users\\dev", (path, mode) => {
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

test("a forged row in the agent-writable ~/.omp is never launched, even with a Windows ACE; an engine-store row is", async () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const env = { LUCID_DATA_ROOT: join(tmp, "data") };
  const home = join(tmp, "home");
  const file = grantsFile(env, home)!;
  const legacy = legacyGrantsFile(env, home)!;
  saveGrants({ grants: [grant("D:\\Approved")] }, file);
  mkdirSync(join(home, ".omp"), { recursive: true });
  // The agent appends a former helper-backend workspace: that folder really carries the sandbox SID's ACE.
  await Bun.write(legacy, JSON.stringify({ grants: [grant("D:\\FormerWorkspace", "rw")] }));
  const aceEverywhere = () => true;
  expect(migrateLegacyGrants(aceEverywhere, file, legacy, "C:\\Users\\dev")).toBe(0); // the engine store exists: never re-read
  const plan = mxcFolderPlan(noPolicy, loadGrants(file).grants, "C:\\Users\\dev", aceEverywhere);
  expect(plan.grantRx).toEqual(["D:\\Approved"]);
  expect(plan.grantRw).toEqual([]);
});

test("the one-time move out of ~/.omp keeps only rows that pass the launch checks", async () => {
  tmp = mkdtempSync(join(tmpdir(), "lucid-grants-"));
  const file = join(tmp, "data", "sandbox-grants.json");
  const legacy = join(tmp, "home", ".omp", "lucid-sandbox-grants.json");
  mkdirSync(join(tmp, "home", ".omp"), { recursive: true });
  await Bun.write(legacy, JSON.stringify({ grants: [grant("D:/Kept/"), grant("d:/kept", "rw"), grant("D:\\NoAce", "rw"), grant("C:\\"), grant("C:\\Users"), { path: "D:\\Bad", mode: "full" }] }));
  const checked: string[] = [];
  const verify = (path: string) => { checked.push(path); return normalizeGrantPath(path) === "d:\\kept"; };
  expect(migrateLegacyGrants(verify, file, legacy, "C:\\Users\\dev")).toBe(1);
  expect(loadGrants(file).grants).toEqual([grant("D:/Kept/")]); // the newest row per folder, as the plan judged it
  expect(checked).toEqual(["D:\\Kept", "D:\\NoAce"]); // too-broad and malformed rows never reach the helper
  await Bun.write(legacy, JSON.stringify({ grants: [grant("D:\\Later", "rw")] }));
  expect(migrateLegacyGrants(() => true, file, legacy, "C:\\Users\\dev")).toBe(0); // once only
  expect(loadGrants(file).grants).toEqual([grant("D:/Kept/")]);
});

test(`MXC verifies at most ${MXC_FOLDER_CHECKS_MAX} saved folders per launch`, () => {
  const rows = Array.from({ length: MXC_FOLDER_CHECKS_MAX + 3 }, (_, i) => grant(`D:\\F${i}`));
  let checks = 0;
  const plan = mxcFolderPlan(noPolicy, rows, "C:\\Users\\dev", () => { checks++; return true; });
  expect(checks).toBe(MXC_FOLDER_CHECKS_MAX);
  expect(plan.grantRx).toEqual(rows.slice(0, MXC_FOLDER_CHECKS_MAX).map(r => r.path));
  expect(plan.skipped.map(s => s.entry)).toEqual(rows.slice(MXC_FOLDER_CHECKS_MAX).map(r => r.path));
});
