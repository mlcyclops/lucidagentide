// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// #779: the coach card must never sit over the composer or over its own target.
import { describe, expect, test } from "bun:test";
import { coachCardPos, type Box } from "./tour.ts";

const box = (left: number, top: number, w: number, h: number): Box => ({ left, top, right: left + w, bottom: top + h });
const hits = (a: Box, b: Box) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
const card = { width: 320, height: 220 };
const VW = 1440, VH = 900;
const composer = box(60, 780, 1000, 100);

describe("coachCardPos (#779)", () => {
  test("bottom rail anchor: card beside the rail clears the composer", () => {
    const target = box(10, 820, 36, 36);
    const p = coachCardPos(target, card, VW, VH, "right", [composer]);
    const c = box(p.x, p.y, card.width, card.height);
    expect(hits(c, composer)).toBe(false);
    expect(hits(c, target)).toBe(false);
    expect(p.y).toBeGreaterThanOrEqual(8);
  });

  test("composer target: card sits above it, never over the input", () => {
    const target = box(70, 800, 1200, 40);
    const p = coachCardPos(target, card, VW, VH, "auto", [composer]);
    const c = box(p.x, p.y, card.width, card.height);
    expect(hits(c, composer)).toBe(false);
    expect(hits(c, target)).toBe(false);
  });

  test("top anchor with room beside it keeps the side placement", () => {
    const target = box(10, 100, 36, 36);
    expect(coachCardPos(target, card, VW, VH, "right", [composer])).toEqual({ x: 60, y: 96 });
  });

  test("lift rechecks: clearing the composer must not land on the mascot tile above it", () => {
    const mascot = box(40, 700, 120, 40);
    const target = box(10, 820, 36, 36);
    const p = coachCardPos(target, card, VW, VH, "right", [composer, mascot]);
    const c = box(p.x, p.y, card.width, card.height);
    expect(hits(c, composer) || hits(c, mascot)).toBe(false);
  });

  test("target-less step is centered, then lifted off a keep-out box", () => {
    expect(coachCardPos(null, card, VW, VH, undefined, [])).toEqual({ x: 560, y: 340 });
    const mascot = box(600, 500, 120, 40);
    const p = coachCardPos(null, card, VW, VH, undefined, [mascot]);
    expect(hits(box(p.x, p.y, card.width, card.height), mascot)).toBe(false);
  });

  test("side left flips right of the target when there is no room", () => {
    const p = coachCardPos(box(10, 100, 36, 36), card, VW, VH, "left", []);
    expect(p.x).toBe(60);
  });
});
