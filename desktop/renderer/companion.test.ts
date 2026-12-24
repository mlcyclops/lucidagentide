// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { companion, frameAddress, openPlace, turnToShow } from "./companion.ts";

const control = (hidden = false) => { const c = { hidden, clicks: 0, click() { this.clicks++; } }; return c as typeof c & HTMLElement; };

describe("the window beside the Rust app", () => {
  test("without the Rust app's web view an address is as it always was", () => {
    expect(companion()).toBeNull();
    expect(frameAddress("/api/preview/serve?path=a", "tok en", null)).toBe("/api/preview/serve?path=a&t=tok%20en");
    expect(frameAddress("/api/preview/serve?path=a", "", null)).toBe("/api/preview/serve?path=a");
  });

  test("beside the Rust app an address carries a ticket and never the token", () => {
    const asked: string[] = [];
    const c = { openAt: "world", frameTicket: (a: string) => { asked.push(a); return "abc"; } };
    expect(frameAddress("/api/kgw/asset?id=1", "token", c)).toBe("/api/kgw/asset?id=1&k=abc");
    expect(asked).toEqual(["/api/kgw/asset?id=1"]);
  });

  test("a place is opened with its own controls, in order, once they show", async () => {
    const rail = control(true), tab = control(), found: Record<string, HTMLElement> = { "#railStudio": rail };
    let waited = 0;
    const pause = async (): Promise<void> => { if (++waited === 3) { rail.hidden = false; found['[data-studio-tab="design"]'] = tab; } };
    expect(await openPlace("design", (s) => found[s] ?? null, pause)).toBe(true);
    expect([rail.clicks, tab.clicks, waited]).toEqual([1, 1, 3]);
  });

  test("a turn that ended before this window asked is shown once; what ended before it opened is not", () => {
    const ended = { turnId: "t2", running: false }, runs = { turnId: "t3", running: true };
    expect(turnToShow(null, undefined)).toBeNull();
    expect(turnToShow(ended, undefined)).toBeNull(); // the first look: it is in the session this window loaded
    expect(turnToShow(ended, null)).toBe("show"); // there was none at the first look
    expect(turnToShow(ended, "t1")).toBe("show");
    expect(turnToShow(ended, "t2")).toBeNull();
    expect(turnToShow(runs, "t2")).toBe("follow");
    expect(turnToShow(runs, undefined)).toBe("follow");
  });

  test("an unknown or absent place opens nothing", async () => {
    expect(await openPlace("constructor", () => control(), async () => {})).toBe(false);
    expect(await openPlace("world", () => null, async () => {})).toBe(false);
  });
});
