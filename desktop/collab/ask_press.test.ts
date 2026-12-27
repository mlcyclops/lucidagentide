// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// One press, one answer (ask_press.ts): the rule every window with an agent's request shares.

import { expect, test } from "bun:test";
import { createAskPress } from "./ask_press.ts";

/** `later` is run by hand, as the browser does after the event's default action. */
function rig() {
  const queue: (() => void)[] = [];
  const p = createAskPress((f) => { queue.push(f); });
  return { p, settle: () => { for (const f of queue.splice(0)) f(); } };
}
const KEY = { code: "KeyA", repeat: false };
const REPEAT = { code: "KeyA", repeat: true };

test("a first press answers; its repeats do not, until the key is pressed again", () => {
  const { p, settle } = rig();
  p.down(KEY);
  expect(p.keyHeld()).toBe(false);
  p.down(REPEAT);
  expect(p.keyHeld()).toBe(true);
  p.down(REPEAT);
  expect(p.keyHeld()).toBe(true);
  p.up(KEY); settle();
  p.down(KEY);
  expect(p.keyHeld()).toBe(false);
});

test("a click a repeating key made does not answer; a pointer click does", () => {
  const { p } = rig();
  p.down({ code: "Enter", repeat: false });
  p.click({ detail: 0 });
  expect(p.clickHeld()).toBe(false); // the press itself
  p.down({ code: "Enter", repeat: true });
  p.click({ detail: 0 });
  expect(p.clickHeld()).toBe(true);
  p.click({ detail: 1 });
  expect(p.clickHeld()).toBe(false);
});

test("after a change, a key that was down answers only with a new press", () => {
  const { p, settle } = rig();
  p.down({ code: "Space", repeat: false });
  p.changed();
  expect(p.keyHeld()).toBe(true);
  p.up({ code: "Space" });
  p.click({ detail: 0 }); // the button's click for Space comes with the release
  expect(p.clickHeld()).toBe(true);
  settle();
  expect(p.keyHeld()).toBe(false);
  p.down({ code: "Space", repeat: false });
  p.up({ code: "Space" });
  p.click({ detail: 0 });
  expect(p.clickHeld()).toBe(false);
});

test("a change with no key down holds nothing back; a window that lost the keyboard starts fresh", () => {
  const { p } = rig();
  p.changed();
  p.click({ detail: 0 });
  expect(p.clickHeld()).toBe(false);
  p.down(KEY); p.down(REPEAT); p.changed();
  p.blur();
  expect(p.keyHeld()).toBe(false);
});
