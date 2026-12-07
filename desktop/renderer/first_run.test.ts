// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { firstRunEsc } from "./first_run.ts";

/** A keydown-shaped event; `stopped` records whether a handler consumed it. */
function press(target: EventTarget, key: string): { stopped: boolean; prevented: boolean } {
  const e = new Event("keydown", { cancelable: true }) as Event & { key: string };
  e.key = key;
  let stopped = false;
  const stop = e.stopImmediatePropagation.bind(e);
  e.stopImmediatePropagation = () => { stopped = true; stop(); };
  target.dispatchEvent(e);
  return { stopped, prevented: e.defaultPrevented };
}

describe("firstRunEsc (#778)", () => {
  test("Esc runs the skip choice once, consumes the press, and removes itself", () => {
    const t = new EventTarget();
    let runs = 0;
    firstRunEsc(() => runs++, () => false, t);
    expect(press(t, "Enter")).toEqual({ stopped: false, prevented: false });
    expect(runs).toBe(0);
    expect(press(t, "Escape")).toEqual({ stopped: true, prevented: true });
    expect(press(t, "Escape")).toEqual({ stopped: false, prevented: false });
    expect(runs).toBe(1);
  });

  test("while another surface covers the modal (boot cinematic), Esc is left for it", () => {
    const t = new EventTarget();
    let covered = true;
    let runs = 0;
    firstRunEsc(() => runs++, () => covered, t);
    expect(press(t, "Escape")).toEqual({ stopped: false, prevented: false });
    expect(runs).toBe(0);
    covered = false; // cinematic gone: the modal is on top now
    expect(press(t, "Escape").stopped).toBe(true);
    expect(runs).toBe(1);
  });

  test("the remover detaches the listener (button close paths)", () => {
    const t = new EventTarget();
    let runs = 0;
    const off = firstRunEsc(() => runs++, () => false, t);
    off();
    expect(press(t, "Escape").stopped).toBe(false);
    expect(runs).toBe(0);
  });
});
