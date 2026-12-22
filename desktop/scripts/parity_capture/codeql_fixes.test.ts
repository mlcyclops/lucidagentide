// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { expect, test } from "bun:test";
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

test("parseCommand splits quotes without a shell", () => {
  expect(parseCommand('sh --title "Parity stand-in" --text \'a b\'')).toEqual(["sh", "--title", "Parity stand-in", "--text", "a b"]);
  // metacharacters inside quotes stay one literal argument
  expect(parseCommand('sh "x; rm -rf / $(id) `id` | cat"')).toEqual(["sh", "x; rm -rf / $(id) `id` | cat"]);
});

test("parseCommand refuses unquoted shell syntax, empty input and unknown programs", () => {
  for (const bad of ["sh; rm -rf /", "sh && id", "sh $(id)", "sh `id`", "sh | cat", "sh > /tmp/x", "sh 'open", "", "   "]) {
    expect(() => parseCommand(bad)).toThrow();
  }
  expect(() => parseCommand("no-such-program-xyz")).toThrow(/not found/);
  expect(() => parseCommand("./no/such/file")).toThrow(/not found/);
});
