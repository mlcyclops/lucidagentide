// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
// @ts-ignore .mjs without types
import { isOverlayScript } from "./electron_backend.mjs";
// @ts-ignore .mjs without types
import { parseCommand } from "./native_backend.mjs";

test("isOverlayScript matches only the frame-step headers", () => {
  expect(isOverlayScript("// Virtual clock for frame-stepped capture. Install as an init script")).toBe(true);
  expect(isOverlayScript("// Demo overlay for frame-stepped capture (init script")).toBe(true);
  // the old /^\/\/ (Virtual clock|Demo overlay)|vclock|__demo|__vclock/ accepted all of these
  expect(isOverlayScript('try { localStorage.setItem("lucid.theme", "vclock"); } catch {}')).toBe(false);
  expect(isOverlayScript("window.__demo = 1; // Virtual clock for frame-stepped capture")).toBe(false);
  expect(isOverlayScript("(() => { window.__vclock = null; })();")).toBe(false);
});

const exe = process.execPath; // exists on every OS; quoted so a Windows path's backslashes stay literal
test("parseCommand splits quotes without a shell", () => {
  expect(parseCommand(`"${exe}" --title "Parity stand-in" --text 'a b'`)).toEqual([exe, "--title", "Parity stand-in", "--text", "a b"]);
  // metacharacters inside quotes stay one literal argument
  expect(parseCommand(`"${exe}" "x; rm -rf / $(id) \`id\` | cat"`)).toEqual([exe, "x; rm -rf / $(id) `id` | cat"]);
});

test("parseCommand refuses unquoted shell syntax, empty input and unknown programs", () => {
  for (const bad of [`"${exe}"; rm -rf /`, `"${exe}" && id`, `"${exe}" $(id)`, `"${exe}" \`id\``, `"${exe}" | cat`, `"${exe}" > /tmp/x`, `"${exe}" 'open`, "", "   "]) {
    expect(() => parseCommand(bad)).toThrow();
  }
  expect(() => parseCommand("no-such-program-xyz")).toThrow(/not found/);
  expect(() => parseCommand("./no/such/file")).toThrow(/not found/);
});

// A temp folder on the search path holding files named like programs, so no real shell binary is needed (Windows has sh.exe).
function withPrograms(names: string[], run: (dir: string) => void) {
  const dir = mkdtempSync(join(tmpdir(), "parity-cmd-"));
  try {
    for (const n of names) writeFileSync(join(dir, n), "");
    run(dir);
  } finally { rmSync(dir, { recursive: true, force: true }); }
}

test("parseCommand returns the program as an absolute path of a file", () => {
  withPrograms(["myapp"], (dir) => {
    expect(parseCommand("myapp --x", dir)).toEqual([join(dir, "myapp"), "--x"]);
    expect(parseCommand(`'${relative(process.cwd(), join(dir, "myapp"))}'`, "")).toEqual([join(dir, "myapp")]);
    mkdirSync(join(dir, "adir"));
    expect(() => parseCommand("adir", dir)).toThrow(/not found/);
    expect(() => parseCommand(`'${dir}'`, "")).toThrow(/not found/);
  });
});

test("parseCommand refuses a shell that would interpret a command string", () => {
  withPrograms(["sh", "bash"], (dir) => {
    for (const bad of ['sh -c "rm -rf /"', 'bash -ec "id"', 'bash --norc -lc "id"', `'${join(dir, "sh")}' -e -c id`]) {
      expect(() => parseCommand(bad, dir)).toThrow(/shell/);
    }
    // a script file is fine, and so is a -c that belongs to the script
    expect(parseCommand("sh run.sh -c", dir)).toEqual([join(dir, "sh"), "run.sh", "-c"]);
  });
});
