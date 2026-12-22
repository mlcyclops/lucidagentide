// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0837: the GUI settings file lives in the engine data root, which the contained agent is never granted,
// instead of ~/.omp, which it can write. The omp overlays and the engine vault stay where they were.

import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { judgmentOverlayFile, keyVaultDir, load, migrateLegacySettings, ompStateFile, save, setSettingsDataRoot, settingsFile } from "./settings_store.ts";

const saved = { file: process.env.LUCID_GUI_SETTINGS_FILE, root: process.env.LUCID_DATA_ROOT };
const dirs: string[] = [];
const scratch = (): string => { const d = mkdtempSync(join(tmpdir(), "lucid-settings-loc-")); dirs.push(d); return d; };
const legacy = join(homedir(), ".omp", "lucid-gui.json");
afterEach(() => {
  setSettingsDataRoot(null);
  for (const [k, v] of [["LUCID_GUI_SETTINGS_FILE", saved.file], ["LUCID_DATA_ROOT", saved.root]] as const) {
    if (v === undefined) delete process.env[k]; else process.env[k] = v;
  }
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});
const quiet = <T>(fn: () => T): T => { const orig = console.error; console.error = () => {}; try { return fn(); } finally { console.error = orig; } };

describe("where the settings file is", () => {
  test("the seam wins; then the engine data root; then ~/.omp for a standalone engine", () => {
    const root = scratch();
    delete process.env.LUCID_GUI_SETTINGS_FILE;
    delete process.env.LUCID_DATA_ROOT;
    expect(settingsFile()).toBe(legacy);
    process.env.LUCID_DATA_ROOT = root;
    expect(settingsFile()).toBe(join(root, "lucid-gui.json"));
    process.env.LUCID_DATA_ROOT = join(homedir(), ".omp", "data"); // a data root inside ~/.omp is not one
    expect(settingsFile()).toBe(legacy);
    process.env.LUCID_GUI_SETTINGS_FILE = join(root, "seam.json");
    expect(settingsFile()).toBe(join(root, "seam.json"));
  });

  test("Electron main names its userData, so it reads the engine's file", () => {
    const root = scratch();
    delete process.env.LUCID_GUI_SETTINGS_FILE;
    delete process.env.LUCID_DATA_ROOT;
    setSettingsDataRoot(root);
    expect(settingsFile()).toBe(join(root, "lucid-gui.json"));
  });

  test("a setting saved with a data root lands there, never in ~/.omp; the vault and the omp overlays do not move", () => {
    const root = scratch();
    delete process.env.LUCID_GUI_SETTINGS_FILE;
    process.env.LUCID_DATA_ROOT = root;
    const before = existsSync(legacy) ? readFileSync(legacy, "utf8") : null;
    // Never let this save reach the real profile: stop here unless the file resolves inside the scratch root.
    if (settingsFile() !== join(root, "lucid-gui.json")) throw new Error(`settingsFile() resolved to ${settingsFile()}, not the scratch data root; not saving`);
    // A temp vault for this save only: the vault folder follows ompStateFile, never the data root.
    process.env.LUCID_ENGINE_VAULT_DIR = join(root, "vault-for-test");
    try {
      quiet(() => save({ username: "operator", sandboxWindowsMode: "on" }));
      expect(JSON.parse(readFileSync(join(root, "lucid-gui.json"), "utf8"))).toMatchObject({ username: "operator", sandboxWindowsMode: "on" });
      expect(existsSync(legacy) ? readFileSync(legacy, "utf8") : null).toBe(before);
      expect(quiet(() => load()).sandboxWindowsMode).toBe("on");
    } finally { delete process.env.LUCID_ENGINE_VAULT_DIR; }
    expect(ompStateFile()).toBe(legacy);
    expect(keyVaultDir()).toBe(join(homedir(), ".omp", "lucid-engine-vault"));
    expect(judgmentOverlayFile()).toBe(join(homedir(), ".omp", "lucid-judgment.yml"));
  });
});

describe("the one-time copy from ~/.omp", () => {
  const seed = (dir: string, body: object): string => {
    mkdirSync(dir, { recursive: true });
    const f = join(dir, "lucid-gui.json");
    writeFileSync(f, JSON.stringify(body));
    writeFileSync(`${f}.bak`, JSON.stringify({ ...body, gen: "bak" }));
    return f;
  };

  test("copies the file and its backup once, and never overwrites the data-root file", () => {
    delete process.env.LUCID_GUI_SETTINGS_FILE;
    const old = seed(join(scratch(), "omp"), { username: "operator", workspace: "D:\\work" });
    const file = join(scratch(), "data", "lucid-gui.json");
    expect(quiet(() => migrateLegacySettings(file, old))).toBe(true);
    expect(JSON.parse(readFileSync(file, "utf8"))).toEqual({ username: "operator", workspace: "D:\\work" });
    expect(JSON.parse(readFileSync(`${file}.bak`, "utf8")).gen).toBe("bak");
    expect(JSON.parse(readFileSync(old, "utf8")).username).toBe("operator"); // an older build still reads its own copy
    // Later edits to the old file (the contained agent can write ~/.omp) never reach the data-root file.
    writeFileSync(old, JSON.stringify({ sandboxWindowsMode: "off", workspace: "C:\\" }));
    expect(migrateLegacySettings(file, old)).toBe(false);
    expect(JSON.parse(readFileSync(file, "utf8"))).toEqual({ username: "operator", workspace: "D:\\work" });
  });

  test("nothing to copy, the seam, or the same file: no copy", () => {
    const root = scratch();
    delete process.env.LUCID_GUI_SETTINGS_FILE;
    expect(migrateLegacySettings(join(root, "a", "lucid-gui.json"), join(root, "missing.json"))).toBe(false);
    const old = seed(join(root, "omp"), { username: "x" });
    expect(migrateLegacySettings(old, old)).toBe(false);
    process.env.LUCID_GUI_SETTINGS_FILE = join(root, "seam.json");
    expect(migrateLegacySettings(join(root, "b", "lucid-gui.json"), old)).toBe(false);
    expect(existsSync(join(root, "b"))).toBe(false);
  });
});
