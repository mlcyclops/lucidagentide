// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The stills path runs from a fresh clone with nothing under ~/.agents: its page clock and overlay are vendored in the
// repository. The --video path is the one that still loads external scripts, and it must fail with a clear sentence
// when they are absent.
import { describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import { installPageClock, isPageClockScript } from "./page_clock.mjs";
// @ts-ignore .mjs without types
import { loadFrameStep, loadRecordSlot } from "./external_video.mjs";

// A minimal stand-in for the electron backend's tab shim: it records installed init scripts.
function fakeTab() {
  let next = 1;
  const scripts: { id: string; source: string }[] = [];
  const calls: string[] = [];
  return {
    scripts,
    calls,
    async initScripts() { return scripts.map((s) => ({ ...s })); },
    async addInitScript(source: string) { const id = String(next++); scripts.push({ id, source }); return id; },
    async removeInitScript(id: string) { const i = scripts.findIndex((s) => s.id === id); if (i >= 0) scripts.splice(i, 1); },
    async reload() { calls.push("reload"); },
    async run(fn: unknown, { args = [] as unknown[] } = {}) { calls.push(`run:${JSON.stringify(args[0])}`); return (fn as (c: unknown, ...a: unknown[]) => unknown)({ page: { setViewport() {} } }, ...args); },
  };
}

describe("vendored page clock", () => {
  test("installs the clock and overlay from the repo, sets the viewport and reloads", async () => {
    const tab = fakeTab();
    await installPageClock(tab, { width: 1440, height: 900 });
    expect(tab.scripts.length).toBe(2);
    expect(tab.scripts.every((s) => isPageClockScript(s.source))).toBe(true);
    expect(tab.scripts[0].source).toContain("window.__vclock"); // the real clock, not a stub
    expect(tab.scripts[1].source).toContain("window.__demo");
    expect(tab.calls).toContain('run:{"width":1440,"height":900,"deviceScaleFactor":1}');
    expect(tab.calls).toContain("reload");
  });
  test("a second install does not add a duplicate, and replaces an older copy", async () => {
    const tab = fakeTab();
    await installPageClock(tab);
    const ids = tab.scripts.map((s) => s.id);
    await installPageClock(tab); // identical sources: nothing changes
    expect(tab.scripts.map((s) => s.id)).toEqual(ids);
    tab.scripts[0].source += "\n// an older build left this"; // pretend the first is an older copy
    await installPageClock(tab);
    expect(tab.scripts.length).toBe(2); // the stale one was removed and replaced, not stacked
    expect(tab.scripts.every((s) => isPageClockScript(s.source))).toBe(true);
  });
  test("isPageClockScript is false for an unrelated init script", () => {
    expect(isPageClockScript("// Date freeze\nwindow.Date = Date;")).toBe(false);
  });
});

describe("the stills path needs nothing under ~/.agents", () => {
  test("its modules import with HOME empty and LUCID_FSC_DIR unset", () => {
    const home = mkdtempSync(join(tmpdir(), "parity-nohome-"));
    try {
      const env = { ...process.env } as Record<string, string | undefined>;
      env.HOME = home;
      delete env.LUCID_FSC_DIR;
      delete env.LUCID_RRF_DIR;
      const code = `const m = await import(${JSON.stringify(join(import.meta.dir, "page_clock.mjs"))});
        await import(${JSON.stringify(join(import.meta.dir, "cli.mjs").replace(/cli\.mjs$/, "driver.mjs"))});
        await import(${JSON.stringify(join(import.meta.dir, "manifest.mjs"))});
        await import(${JSON.stringify(join(import.meta.dir, "post.mjs"))});
        await import(${JSON.stringify(join(import.meta.dir, "electron_backend.mjs"))});
        await import(${JSON.stringify(join(import.meta.dir, "native_backend.mjs"))});
        const tab = { _s: [], async initScripts() { return this._s.map((x) => ({ ...x })); }, async addInitScript(s) { const id = String(this._s.length + 1); this._s.push({ id, source: s }); return id; }, async removeInitScript() {}, async reload() {}, async run(fn, o) { return fn({ page: { setViewport() {} } }, ...(o?.args ?? [])); } };
        await m.installPageClock(tab);
        if (tab._s.length !== 2) { console.error("installed " + tab._s.length + " scripts"); process.exit(3); }
        console.log("OK");`;
      const r = spawnSync(process.execPath, ["-e", code], { env, encoding: "utf8" });
      expect(r.stderr + r.stdout).toContain("OK");
      expect(r.status).toBe(0);
    } finally { rmSync(home, { recursive: true, force: true }); }
  });
});

describe("the video path fails clearly when its external scripts are absent", () => {
  const empty = () => { const d = mkdtempSync(join(tmpdir(), "parity-novid-")); return d; };
  test("loadFrameStep names the file, the path and stills mode", async () => {
    const d = empty();
    const saved = process.env.LUCID_FSC_DIR;
    process.env.LUCID_FSC_DIR = d;
    try { await expect(loadFrameStep()).rejects.toThrow(/frame-step\.mjs.*not found.*stills mode/s); }
    finally { if (saved === undefined) delete process.env.LUCID_FSC_DIR; else process.env.LUCID_FSC_DIR = saved; rmSync(d, { recursive: true, force: true }); }
  });
  test("loadRecordSlot names record-slot.mjs and the override variable", async () => {
    const d = empty();
    const saved = process.env.LUCID_RRF_DIR;
    process.env.LUCID_RRF_DIR = d;
    try { await expect(loadRecordSlot()).rejects.toThrow(/record-slot\.mjs.*LUCID_RRF_DIR/s); }
    finally { if (saved === undefined) delete process.env.LUCID_RRF_DIR; else process.env.LUCID_RRF_DIR = saved; rmSync(d, { recursive: true, force: true }); }
  });
});
