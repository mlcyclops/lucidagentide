// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dock_806.test.ts - #806: the dock used last is on top, and one Escape acts on the top dock only.

import { describe, expect, test } from "bun:test";
import { DOCK_Z, DOCK_ESC_OVERLAYS, dockEscapes, restackDocks, topDock, type DockLike } from "./share_dock.ts";

const mk = (z = "", hidden = false): DockLike => ({ hidden, style: { zIndex: z }, contains: () => false });

describe("topDock", () => {
  test("the most recently raised dock wins, not the later one in the DOM", () => {
    const fleet = mk("57"), tl = mk("56");
    expect(topDock([fleet, tl])).toBe(fleet);
  });
  test("ties fall back to DOM order; hidden docks never count", () => {
    const a = mk(), b = mk(), c = mk("90", true);
    expect(topDock([a, b, c])).toBe(b);
    expect(topDock([c])).toBeNull();
  });
});

describe("dockEscapes", () => {
  const body = {} as unknown;
  test("focus inside the dock: Escape acts", () => {
    const d: DockLike = { hidden: false, style: { zIndex: "" }, contains: (n) => n === "in" };
    expect(dockEscapes(d, { key: "Escape", defaultPrevented: false }, "in", body, [d, mk("99")])).toBe(true);
  });
  test("focus on body: only the top dock acts", () => {
    const top = mk("60"), under = mk("56");
    const ev = { key: "Escape", defaultPrevented: false };
    expect(dockEscapes(top, ev, body, body, [top, under])).toBe(true);
    expect(dockEscapes(under, ev, body, body, [top, under])).toBe(false);
  });
  test("a consumed Escape, another key, or a hidden dock does nothing", () => {
    const d = mk("60");
    expect(dockEscapes(d, { key: "Escape", defaultPrevented: true }, body, body, [d])).toBe(false);
    expect(dockEscapes(d, { key: "Enter", defaultPrevented: false }, body, body, [d])).toBe(false);
    const h = mk("60", true);
    expect(dockEscapes(h, { key: "Escape", defaultPrevented: false }, body, body, [h])).toBe(false);
  });
  test("an open overlay owns a body-focus Escape, but focus inside a dock still wins", () => {
    const d = mk("60");
    expect(dockEscapes(d, { key: "Escape", defaultPrevented: false }, body, body, [d], true)).toBe(false);
    const f: DockLike = { hidden: false, style: { zIndex: "" }, contains: (n) => n === "in" };
    expect(dockEscapes(f, { key: "Escape", defaultPrevented: false }, "in", body, [f], true)).toBe(true);
  });
  test("scrim dialogs own Escape; the always-present palette only when shown", () => {
    const sels = DOCK_ESC_OVERLAYS.split(",").map((x) => x.trim());
    for (const s of [".cst-scrim", ".goal-scrim", ".fb-scrim", ".figma-modal", ".scrim", ".palette.show"]) expect(sels).toContain(s);
    expect(sels).not.toContain(".palette");
  });
});

describe("restackDocks", () => {
  test("raising many times keeps z in a fixed band in last-used order", () => {
    const a = mk(), b = mk(), c = mk(), all = [a, b, c];
    for (let i = 0; i < 50; i++) for (const d of all) restackDocks(all, d);
    restackDocks(all, b);
    expect([a, b, c].map((d) => Number(d.style.zIndex))).toEqual([DOCK_Z, DOCK_Z + 2, DOCK_Z + 1]);
    expect(topDock(all)).toBe(b);
  });
});
