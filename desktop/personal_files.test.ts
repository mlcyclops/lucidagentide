// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/personal_files.test.ts - the store files on disk: what an unfinished write left behind, a link to a file
// that is not there, a save after lock and a write that fails half way. Every passphrase and fact is made up.

import { afterAll, beforeAll, beforeEach, expect, test } from "bun:test";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PersonalStore, UNREACHABLE } from "../harness/personal/store.ts";
import {
  changePersonalPassphrase, destroyCui, lockPersonal, setupCui, setupPersonal, unlockCui, unlockPersonal,
} from "./personal.ts";
import { setPersonalization } from "./settings_store.ts";

const PASS = "correct-horse-battery";
const NEXT = "staple-battery-horse";
let dir = "";
const saved = { personal: process.env.LUCID_PERSONAL_DIR, settings: process.env.LUCID_GUI_SETTINGS_FILE };
const main = () => join(dir, "lucid-personal.kg.enc");
const protectors = () => join(dir, "lucid-personal.kg.protectors.json");
const cui = () => join(dir, "lucid-cui.kg.enc");

/** A file named as an unfinished write names it, and one that only looks alike. */
function leaveBeside(path: string): [ours: string, other: string] {
  const files: [string, string] = [`${path}.4711.0a1b2c3d.tmp`, `${path}.4711.backup.tmp`];
  for (const file of files) writeFileSync(file, "left");
  return files;
}
function gone(files: [string, string][]): void {
  for (const [ours, other] of files) {
    expect([ours, existsSync(ours)]).toEqual([ours, false]);
    expect([other, existsSync(other)]).toEqual([other, true]);
  }
}

beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "lucid-files-"));
  process.env.LUCID_PERSONAL_DIR = dir;
  process.env.LUCID_GUI_SETTINGS_FILE = join(dir, "gui.json");
});
afterAll(() => {
  lockPersonal();
  for (const [k, v] of [["LUCID_PERSONAL_DIR", saved.personal], ["LUCID_GUI_SETTINGS_FILE", saved.settings]] as const) {
    if (v === undefined) delete process.env[k]; else process.env[k] = v;
  }
  rmSync(dir, { recursive: true, force: true });
});
beforeEach(() => {
  lockPersonal();
  for (const name of readdirSync(dir)) if (name.startsWith("lucid-")) rmSync(join(dir, name), { recursive: true, force: true });
  setPersonalization(true);
});

test("what an unfinished write left goes with an open, a passphrase change and a destroy", () => {
  expect(setupPersonal(PASS).ok).toBe(true);
  expect(setupCui(PASS).ok).toBe(true);
  lockPersonal();

  let left = [main(), protectors(), cui()].map(leaveBeside);
  expect(unlockPersonal(PASS).ok).toBe(true);
  gone(left);

  left = [main(), protectors()].map(leaveBeside);
  expect(changePersonalPassphrase("main", PASS, NEXT)).toEqual({ ok: true });
  gone(left);

  expect(unlockCui(PASS).ok).toBe(true);
  left = [leaveBeside(cui())];
  expect(changePersonalPassphrase("cui", PASS, NEXT)).toEqual({ ok: true });
  gone(left);

  left = [leaveBeside(cui())];
  expect(destroyCui()).toMatchObject({ ok: true, destroyed: true });
  gone(left);
  left = [leaveBeside(cui())]; // also when the store file is gone already
  expect(destroyCui()).toMatchObject({ ok: true, destroyed: false });
  gone(left);
});

test("a leftover that cannot be removed fails the destroy, and the store stays", () => {
  expect(setupCui(PASS).ok).toBe(true);
  mkdirSync(`${cui()}.4711.0a1b2c3d.tmp`); // a folder under such a name cannot be removed as a file
  expect(destroyCui().ok).toBe(false);
  expect(existsSync(cui())).toBe(true);
});

test.skipIf(process.platform === "win32")("a store that is a link to a missing file is not replaced by a new one", () => {
  symlinkSync(join(dir, "unmounted", "store.enc"), main());
  symlinkSync(join(dir, "unmounted", "cui.enc"), cui());
  for (const answer of [setupPersonal(PASS), unlockPersonal(PASS), setupCui(PASS), unlockCui(PASS), destroyCui()]) {
    expect(answer).toEqual({ ok: false, error: UNREACHABLE });
  }
  expect(lstatSync(main()).isSymbolicLink()).toBe(true);
  expect(lstatSync(cui()).isSymbolicLink()).toBe(true);
});

test.skipIf(process.platform === "win32")("a destroyed linked store takes the file it leads to with it", () => {
  expect(setupCui(PASS).ok).toBe(true);
  const drive = join(dir, "drive");
  mkdirSync(drive, { recursive: true });
  const away = join(drive, "lucid-away.enc");
  renameSync(cui(), away);
  symlinkSync(away, cui());
  const both = () => [leaveBeside(away)[0], leaveBeside(cui())[0]];

  let left = both();
  expect(changePersonalPassphrase("cui", PASS, `${PASS} two`)).toEqual({ ok: true });
  expect(left.map((l) => existsSync(l))).toEqual([false, false]);

  // The file cannot be removed: the link stays, and the caller is told.
  chmodSync(drive, 0o500);
  const refused = destroyCui();
  chmodSync(drive, 0o700);
  expect(refused.ok).toBe(false);
  expect([existsSync(away), lstatSync(cui()).isSymbolicLink()]).toEqual([true, true]);

  left = both();
  expect(destroyCui()).toMatchObject({ ok: true, destroyed: true });
  expect([existsSync(away), ...left.map((l) => existsSync(l))]).toEqual([false, false, false]);
  expect(() => lstatSync(cui())).toThrow(); // the link went too
});

test("a save after lock writes nothing, and the passphrase still opens the store", () => {
  const path = join(dir, "lucid-locked.kg.enc");
  const store = PersonalStore.createWithPassphrase(path, PASS);
  const entity = store.upsertEntity("teal cluster", "user:preference", "trusted");
  store.addFact({ entityId: entity, statement: "deploys to the teal cluster", trustLabel: "trusted" });
  store.save();
  const before = readFileSync(path, "utf8");
  store.addFact({ entityId: entity, statement: "learned while the user locked", trustLabel: "trusted" });
  store.lock();
  expect(() => store.save()).toThrow();
  expect(readFileSync(path, "utf8")).toBe(before);
  expect(PersonalStore.openWithPassphrase(path, PASS).graph().facts.length).toBe(1);
});

// A limit on the size of files stands in for a full disk: the write stops part way through.
test.skipIf(process.platform === "win32")("a write that fails half way leaves the store as it was", () => {
  const path = join(dir, "lucid-full.kg.enc");
  const store = PersonalStore.createWithPassphrase(path, PASS);
  const entity = store.upsertEntity("teal cluster", "user:preference", "trusted");
  store.addFact({ entityId: entity, statement: "x".repeat(300_000), trustLabel: "trusted" });
  store.save();
  const before = readFileSync(path, "utf8");
  const script = `
    import { PersonalStore } from "./harness/personal/store.ts";
    const store = PersonalStore.openWithPassphrase(process.env.STORE, ${JSON.stringify(PASS)});
    store.forgetFact(store.graph().facts[0].id);
    try { store.save(); console.log("saved"); } catch (e) { console.log(e.code); }`;
  // `ulimit -f` counts blocks of 512 or 1024 bytes: either way less than the store, more than the lock file.
  const child = Bun.spawnSync(["sh", "-c", `trap '' XFSZ; ulimit -f 128; exec "$0" -e "$1"`, process.execPath, script], {
    cwd: join(import.meta.dir, ".."), env: { ...process.env, STORE: path },
  });
  expect(child.stdout.toString().trim()).toBe("EFBIG");
  expect(readFileSync(path, "utf8")).toBe(before);
  expect(readdirSync(dir).filter((n) => n.startsWith("lucid-full.") && n.endsWith(".tmp"))).toEqual([]);
});
