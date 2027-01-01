// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
// @ts-ignore .ts helper next to the tests
import { testNeeding } from "./test_needs.ts";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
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

  // [manifest, regex the joined error text must match: names the offending field, id or value]
  const bad: Record<string, [any, RegExp]> = {
    "missing id": [withEntry((e) => delete e.id), /\bid\b/i],
    "duplicate id": [(() => { const m: any = example(); m.entries.push(structuredClone(m.entries[0])); return m; })(), /duplicate.*SHELL-BOOT|SHELL-BOOT.*duplicate/i],
    "unknown step kind": [withEntry((e) => (e.steps[0].do = "teleport")), /teleport/],
    "target without role": [withEntry((e) => (e.steps[1].target = { name: "Settings" })), /role/],
    "target without name": [withEntry((e) => (e.steps[1].target = { role: "button" })), /name/],
    "target with only selector (criterion 7)": [withEntry((e) => (e.steps[1].target = { selector: "#tbSettings" })), /role|name/],
    "still_at out of range": [withEntry((e) => (e.still_at = 99)), /still_at/],
    "still_at bad string": [withEntry((e) => (e.still_at = "middle")), /still_at/],
    "still_at negative": [withEntry((e) => (e.still_at = -1)), /still_at/],
    "missing annotate caption": [withEntry((e) => delete e.annotate.caption), /caption/],
    "caption over 90 chars": [withEntry((e) => (e.annotate.caption = "x".repeat(91))), /caption/],
    "bad id pattern": [withEntry((e) => (e.id = "shell boot")), /\bid\b/i],
    "id with slash": [withEntry((e) => (e.id = "SHELL/BOOT")), /\bid\b/i],
    "id with dot dot": [withEntry((e) => (e.id = "..-SHELL")), /\bid\b/i],
    "id path traversal": [withEntry((e) => (e.id = "../ETC-PASSWD")), /\bid\b/i],
    "bad row id": [withEntry((e) => (e.rows = ["SHELL-1"])), /SHELL-1|rows?/],
    "empty rows without rows_pending": [withEntry((e) => (e.rows = [])), /rows_pending|rows/],
  };
  for (const [name, [m, needle]] of Object.entries(bad)) {
    test("rejects: " + name, () => {
      const r = validateManifest(m);
      expect(r.ok).toBe(false);
      expect(r.errors.length).toBeGreaterThan(0);
      expect(r.errors.join("\n")).toMatch(needle);
    });
  }

  test("scroll step: a target, or a dy with an optional container", () => {
    const t = { role: "button", name: "Deep" };
    const ok = [{ do: "scroll", target: t }, { do: "scroll", container: { role: "list", name: "Sessions" }, dy: 400, seconds: 1 }, { do: "scroll", dy: -200 }, { do: "scroll", target: t, optional: true }];
    expect(validateManifest(withEntry((e) => e.steps.push(...ok))).errors).toEqual([]);
    const bad: [any, RegExp][] = [
      [{ do: "scroll" }, /scroll needs a target/],
      [{ do: "scroll", dy: 0 }, /non-zero dy/],
      [{ do: "scroll", dy: "far" }, /non-zero dy/],
      [{ do: "scroll", container: t }, /scroll needs a target/],
      [{ do: "scroll", target: t, dy: 100 }, /not both/],
      [{ do: "scroll", target: { selector: "#x" } }, /role and name/],
      [{ do: "scroll", container: { role: "list" }, dy: 100 }, /container: target needs/],
      [{ do: "scroll", target: t, seconds: 0 }, /seconds/],
    ];
    for (const [step, needle] of bad) expect(validateManifest(withEntry((e) => e.steps.push(step))).errors.join("\n")).toMatch(needle);
  });

  test("at on click, hover and drag; drag; key_down and key_up", () => {
    const t = { role: "img", name: "World view" };
    const ok = [
      { do: "click", target: t, at: { x: 0.5, y: 0.62 } }, { do: "hover", target: t, at: { x: 0, y: 1 } },
      { do: "drag", target: t, at: { x: 0.2, y: 0.5 }, to: { x: 0.8, y: 0.5 }, seconds: 1.2 }, { do: "drag", target: t, to: { x: 0.9, y: 0.1 } },
      { do: "key_down", keys: "w" }, { do: "key_up", keys: "w" },
    ];
    expect(validateManifest(withEntry((e) => e.steps.push(...ok))).errors).toEqual([]);
    const bad: [any, RegExp][] = [
      [{ do: "click", target: t, at: { x: 1.2, y: 0.5 } }, /at must be/],
      [{ do: "click", target: t, at: { x: 0.5 } }, /at must be/],
      [{ do: "hover", target: t, at: [0.5, 0.5] }, /at must be/],
      [{ do: "drag", target: t }, /drag needs to/],
      [{ do: "drag", target: t, to: { x: -0.1, y: 0 } }, /drag needs to/],
      [{ do: "drag", to: { x: 0.5, y: 0.5 } }, /role and name/],
      [{ do: "drag", target: t, to: { x: 0.5, y: 0.5 }, seconds: 0 }, /drag seconds/],
      [{ do: "key_down" }, /key_down needs a keys string/],
      [{ do: "key_up", keys: "" }, /key_up needs a keys string/],
    ];
    for (const [step, needle] of bad) expect(validateManifest(withEntry((e) => e.steps.push(step))).errors.join("\n")).toMatch(needle);
  });

  test("a four-digit inventory row id is accepted", () => {
    expect(validateManifest(withEntry((e) => (e.rows = ["WORLDS-1154", "WORLDS-0001", "VIZ-1045", "SHELL-001"]))).errors).toEqual([]);
    for (const bad of ["SHELL-12", "SHELL-12345"]) expect(validateManifest(withEntry((e) => (e.rows = [bad]))).errors.join("\n")).toContain(bad);
  });

  test("empty rows with rows_pending is accepted", () => {
    const r = validateManifest(withEntry((e) => { e.rows = []; e.rows_pending = "inventory not landed"; }));
    expect(r.errors).toEqual([]);
  });

  test("extra stills: after_step, a file-safe unique name, an optional annotate", () => {
    const a = { target: { role: "button", name: "Settings" }, caption: "menu is open" };
    expect(validateManifest(withEntry((e) => (e.stills = [{ after_step: 1, name: "menu-open", annotate: a }, { after_step: 4, name: "end2" }]))).errors).toEqual([]);
    const bad: [unknown, RegExp][] = [
      [{ after_step: 1, name: "x", annotate: a }, /stills must be an array/],
      [["menu"], /must be an object/],
      [[{ after_step: 5, name: "x" }], /after_step must be a step index 0\.\.4/],
      [[{ after_step: "end", name: "x" }], /after_step/],
      [[{ after_step: 0 }], /name must match/],
      [[{ after_step: 0, name: "../x" }], /name must match/],
      [[{ after_step: 0, name: "Menu Open" }], /name must match/],
      [[{ after_step: 0, name: "x" }, { after_step: 1, name: "x" }], /duplicate still name x/],
      [[{ after_step: 0, name: "x", annotate: { target: a.target } }], /stills\[0\]: annotate\.caption missing/],
      [[{ after_step: 0, name: "x", annotate: { caption: "c" } }], /stills\[0\]: annotate needs a target or a box/],
    ];
    for (const [stills, needle] of bad) expect(validateManifest(withEntry((e) => (e.stills = stills))).errors.join("\n")).toMatch(needle);
  });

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

describe("new step kinds (F)", () => {
  const t = { role: "button", name: "Add" };
  test("wheel, upload, drop, paste, resize, drag button, type fixture are accepted", () => {
    const ok = [
      { do: "wheel", target: t, dy: 300 },
      { do: "wheel", target: t, dy: -120, dx: 40, at: { x: 0.5, y: 0.5 } },
      { do: "upload", target: t, files: ["a.png", "sub/b.pdf"] },
      { do: "drop", target: t, file: "a.png" },
      { do: "paste", target: t, text: "hello" },
      { do: "paste", target: t, file: "img.png" },
      { do: "resize", width: 390, height: 844 },
      { do: "drag", target: t, to: { x: 0.9, y: 0.1 }, button: "middle" },
      { do: "type", target: t, text: { fixture: "note.txt" } },
    ];
    expect(validateManifest(withEntry((e) => e.steps.push(...ok))).errors).toEqual([]);
  });
  const bad: [any, RegExp][] = [
    [{ do: "wheel", target: t }, /wheel needs a numeric dy/],
    [{ do: "wheel", target: t, dy: "x" }, /wheel needs a numeric dy/],
    [{ do: "wheel", target: t, dy: 1, dx: "x" }, /wheel dx must be a number/],
    [{ do: "upload", target: t }, /upload needs a non-empty files array/],
    [{ do: "upload", target: t, files: [] }, /upload needs a non-empty files array/],
    [{ do: "upload", target: t, files: ["/etc/passwd"] }, /must be relative to the manifest folder/],
    [{ do: "upload", target: t, files: ["../secret"] }, /with no "\.\."/],
    [{ do: "drop", target: t }, /drop needs a file fixture/],
    [{ do: "drop", target: t, file: "../x" }, /with no "\.\."/],
    [{ do: "paste", target: t }, /paste needs either text or a file/],
    [{ do: "paste", target: t, text: "a", file: "b.png" }, /not both or neither/],
    [{ do: "paste", target: t, file: "/abs.png" }, /must be relative to the manifest folder/],
    [{ do: "resize" }, /resize needs a positive integer width/],
    [{ do: "resize", width: 0, height: 10 }, /resize needs a positive integer width/],
    [{ do: "resize", width: 10, height: -1 }, /resize needs a positive integer height/],
    [{ do: "drag", target: t, to: { x: 0.5, y: 0.5 }, button: "scroll" }, /drag button must be/],
    [{ do: "type", target: t, text: { fixture: "../x" } }, /must be relative to the manifest folder/],
    [{ do: "type", target: t, text: 5 }, /type needs a text string or/],
  ];
  for (const [step, needle] of bad) test(`rejects ${JSON.stringify(step)}`, () => {
    expect(validateManifest(withEntry((e) => e.steps.push(step))).errors.join("\n")).toMatch(needle);
  });
});

describe("resolveFixture (F): a fixture resolves only inside the manifest folder", () => {
  // @ts-ignore .mjs without types
  const { resolveFixture } = createRequire(import.meta.url)("./manifest.mjs");
  let dir: string;
  beforeAll(() => {
    dir = mkdtempSync(join(tmpdir(), "parity-fix-"));
    writeFileSync(join(dir, "a.png"), "x");
    mkdirSync(join(dir, "sub"));
    writeFileSync(join(dir, "sub", "b.txt"), "y");
  });
  afterAll(() => rmSync(dir, { recursive: true, force: true }));
  test("a present file resolves to its absolute path", () => {
    expect(resolveFixture(dir, "a.png")).toBe(realpathSync(join(dir, "a.png")));
    expect(resolveFixture(dir, "sub/b.txt")).toBe(realpathSync(join(dir, "sub", "b.txt")));
  });
  test("absolute, escaping and missing names throw", () => {
    expect(() => resolveFixture(dir, "/etc/passwd")).toThrow(/not an absolute path/);
    expect(() => resolveFixture(dir, "../a.png")).toThrow(/escapes the manifest folder/);
    expect(() => resolveFixture(dir, "sub/../../a.png")).toThrow(/escapes the manifest folder/);
    expect(() => resolveFixture(dir, "nope.png")).toThrow(/not found/);
    expect(() => resolveFixture(dir, "")).toThrow(/non-empty string/);
  });
  testNeeding(["symlinks"], "a symlink that points outside the folder is refused; one staying inside is allowed", () => {
    const outside = mkdtempSync(join(tmpdir(), "parity-outside-"));
    try {
      writeFileSync(join(outside, "secret"), "s");
      symlinkSync(join(outside, "secret"), join(dir, "escape"));
      expect(() => resolveFixture(dir, "escape")).toThrow(/through a link to outside/);
      symlinkSync(join(dir, "a.png"), join(dir, "inside"));
      expect(resolveFixture(dir, "inside")).toBe(realpathSync(join(dir, "a.png")));
    } finally { rmSync(outside, { recursive: true, force: true }); }
  });
});
