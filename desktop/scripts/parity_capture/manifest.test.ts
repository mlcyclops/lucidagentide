// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import { validateManifest, loadManifest } from "./manifest.mjs";

const example = () => ({
  version: 1,
  defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" },
  entries: [
    {
      id: "SHELL-BOOT",
      rows: ["SHELL-001", "SHELL-002"],
      title: "App boots to the main window",
      setup: [],
      steps: [
        { do: "wait_for", target: { role: "textbox", name: "Message" }, timeout_s: 10 },
        { do: "click", target: { role: "button", name: "Settings", selector: "#tbSettings" } },
        { do: "type", target: { role: "textbox", name: "Search settings" }, text: "theme" },
        { do: "key", keys: "Escape" },
        { do: "settle", seconds: 1 },
      ],
      still_at: "end",
      annotate: { target: { role: "button", name: "Settings" }, caption: "Settings opens from the title bar" },
    },
  ],
});

const withEntry = (patch: (e: any) => void) => {
  const m: any = example();
  patch(m.entries[0]);
  return m;
};

describe("validateManifest", () => {
  test("accepts the spec example", () => {
    const r = validateManifest(example());
    expect(r.errors).toEqual([]);
    expect(r.ok).toBe(true);
  });

  const bad: Record<string, any> = {
    "missing id": withEntry((e) => delete e.id),
    "duplicate id": (() => { const m: any = example(); m.entries.push(structuredClone(m.entries[0])); return m; })(),
    "unknown step kind": withEntry((e) => (e.steps[0].do = "teleport")),
    "target without role": withEntry((e) => (e.steps[1].target = { name: "Settings" })),
    "target without name": withEntry((e) => (e.steps[1].target = { role: "button" })),
    "target with only selector (criterion 7)": withEntry((e) => (e.steps[1].target = { selector: "#tbSettings" })),
    "still_at out of range": withEntry((e) => (e.still_at = 99)),
    "still_at bad string": withEntry((e) => (e.still_at = "middle")),
    "still_at negative": withEntry((e) => (e.still_at = -1)),
    "missing annotate caption": withEntry((e) => delete e.annotate.caption),
    "caption over 90 chars": withEntry((e) => (e.annotate.caption = "x".repeat(91))),
    "bad id pattern": withEntry((e) => (e.id = "shell boot")),
    "bad row id": withEntry((e) => (e.rows = ["SHELL-1"])),
  };
  for (const [name, m] of Object.entries(bad)) {
    test("rejects: " + name, () => {
      const r = validateManifest(m);
      expect(r.ok).toBe(false);
      expect(r.errors.length).toBeGreaterThan(0);
    });
  }

  test("reports every problem of a manifest with several", () => {
    const m: any = example();
    delete m.entries[0].id;
    m.entries[0].steps[0].do = "teleport";
    m.entries[0].steps[1].target = { selector: "#x" };
    delete m.entries[0].annotate.caption;
    m.entries[0].still_at = 99;
    const r = validateManifest(m);
    expect(r.ok).toBe(false);
    expect(r.errors.length).toBeGreaterThanOrEqual(5);
  });
});

describe("loadManifest", () => {
  const write = (obj: unknown) => {
    const p = join(mkdtempSync(join(tmpdir(), "parity-man-")), "m.json");
    writeFileSync(p, JSON.stringify(obj));
    return p;
  };
  test("returns a valid manifest", async () => {
    const m = await loadManifest(write(example()));
    expect(m.entries[0].id).toBe("SHELL-BOOT");
  });
  test("throws listing every error", async () => {
    const m: any = example();
    m.entries[0].steps[0].do = "teleport";
    delete m.entries[0].annotate.caption;
    let msg = "";
    try { await loadManifest(write(m)); } catch (e: any) { msg = String(e.message); }
    expect(msg).toContain("teleport");
    expect(msg.toLowerCase()).toContain("caption");
  });
});
