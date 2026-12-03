// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/toast_stack.test.ts - P-TOAST.2: the toast stack's pure rules: collapsed and expanded offsets
// from mixed heights, the cap of five, the countdown's pause and resume, and the rescue of a fading toast.

import { describe, expect, test } from "bun:test";

import {
  advance, closeLife, collapsedSlots, expandedSlots, FADE_MS, fraction, GAP, GLOW_PAD, MAX_ALIVE, MAX_PEEK, overflow, PEEK, startLife, ticking, touch,
  type Life,
} from "./toast_stack.ts";

/** The bottom edge a slot paints, in the stack's coordinates: its top plus its scaled height, less any cut. */
const bottomOf = (y: number, scale: number, h: number, cut: number): number => y + (h - cut) * scale;

describe("collapsedSlots", () => {
  test("the newest toast sits at the top, full size and full strength", () => {
    expect(collapsedSlots([80])).toEqual([{ y: 0, scale: 1, opacity: 1, clip: -GLOW_PAD, hidden: false }]);
    expect(collapsedSlots([])).toEqual([]);
  });

  test("each older toast peeks PEEK px below the one in front, smaller and dimmer, whatever its height", () => {
    const heights = [80, 120, 50, 60];
    const slots = collapsedSlots(heights);
    for (let i = 1; i < slots.length; i++) {
      const s = slots[i]!;
      const cut = Math.max(0, heights[i]! - heights[0]!);
      expect(bottomOf(s.y, s.scale, heights[i]!, cut)).toBeCloseTo(80 + PEEK * i, 6);
      expect(s.scale).toBeLessThan(slots[i - 1]!.scale);
      expect(s.opacity).toBeLessThan(slots[i - 1]!.opacity);
      expect(s.hidden).toBe(false);
    }
  });

  test("a toast taller than the newest is cut to the newest's height, so only its edge shows", () => {
    const [front, tall] = collapsedSlots([80, 120]);
    expect(front!.clip).toBe(-GLOW_PAD);
    expect(tall!.clip).toBe(40);
    expect(tall!.y).toBeGreaterThanOrEqual(0);
    expect(tall!.y).toBeCloseTo(80 + PEEK - 80 * 0.95, 6);
  });

  test("a toast shorter than the newest sits lower so its bottom still peeks, with no cut", () => {
    const [, short] = collapsedSlots([80, 50]);
    expect(short!.clip).toBe(0);
    expect(short!.y).toBeCloseTo(80 + PEEK - 50 * 0.95, 6);
  });

  test("only MAX_PEEK older toasts show; the rest wait invisible in the last slot", () => {
    const slots = collapsedSlots([70, 70, 70, 70, 70]);
    expect(slots.slice(0, MAX_PEEK + 1).every((s) => !s.hidden && s.opacity > 0)).toBe(true);
    const last = slots[MAX_PEEK]!;
    const extra = slots[MAX_PEEK + 1]!;
    expect(extra.hidden).toBe(true);
    expect(extra.opacity).toBe(0);
    expect(extra.y).toBeCloseTo(last.y, 6);
    expect(extra.scale).toBe(last.scale);
  });
});

describe("expandedSlots", () => {
  test("a column from each toast's own height with GAP between", () => {
    const heights = [80, 120, 50, 64];
    const slots = expandedSlots(heights);
    expect(slots.map((s) => s.y)).toEqual([0, 90, 220, 280]);
    for (let i = 1; i < slots.length; i++) expect(slots[i]!.y - (slots[i - 1]!.y + heights[i - 1]!)).toBe(GAP);
    expect(slots.every((s) => s.scale === 1 && s.opacity === 1 && !s.hidden && s.clip === -GLOW_PAD)).toBe(true);
  });

  test("when the column would not fit, the rest tuck behind the last toast that does", () => {
    const heights = [80, 120, 50, 60, 70];
    const slots = expandedSlots(heights, 260);
    expect(slots.slice(0, 2).map((s) => s.y)).toEqual([0, 90]);
    expect(slots[2]!.scale).toBeLessThan(1);
    expect(slots[3]!.scale).toBeLessThan(slots[2]!.scale);
    const bottom = (i: number) => bottomOf(slots[i]!.y, slots[i]!.scale, heights[i]!, Math.max(0, slots[i]!.clip));
    expect(bottom(2)).toBeCloseTo(210 + PEEK, 6); // below the last full toast (120 tall at y 90)
    expect(bottom(3)).toBeCloseTo(210 + 2 * PEEK, 6);
  });

  test("the first toast is always shown, even when it alone is taller than the room", () => {
    expect(expandedSlots([400, 50], 100).map((s) => s.scale < 1)).toEqual([false, true]);
    expect(expandedSlots([], 100)).toEqual([]);
  });
});

describe("overflow", () => {
  test("more than MAX_ALIVE drops the oldest, one for each over", () => {
    expect(MAX_ALIVE).toBe(5);
    expect(overflow(5)).toBe(0);
    expect(overflow(6)).toBe(1);
    expect(overflow(8)).toBe(3);
    expect(overflow(0)).toBe(0);
  });
});

describe("a toast's life", () => {
  const run = (life: Life, steps: [number, boolean][]): Life => steps.reduce((l, [dt, held]) => advance(l, dt, held), life);

  test("counts down, then fades, then goes", () => {
    let l = startLife(1000);
    expect(l).toMatchObject({ phase: "live", left: 1000, total: 1000 });
    l = advance(l, 400, false);
    expect(l).toMatchObject({ phase: "live", left: 600 });
    l = advance(l, 600, false);
    expect(l.phase).toBe("fading");
    l = advance(l, FADE_MS - 1, false);
    expect(l.phase).toBe("fading");
    expect(advance(l, 1, false).phase).toBe("gone");
  });

  test("an overshoot at the end of the countdown counts as fade, and a huge one skips the fade", () => {
    expect(advance(startLife(1000), 1100, false)).toMatchObject({ phase: "fading", fade: FADE_MS - 100 });
    expect(advance(startLife(1000), 1000 + FADE_MS + 50, false).phase).toBe("gone");
  });

  test("a held stack pauses the countdown and it resumes from what was left", () => {
    let l = startLife(1000);
    l = run(l, [[300, false], [5000, true], [5000, true]]);
    expect(l).toMatchObject({ phase: "live", left: 700 });
    expect(fraction(l)).toBeCloseTo(0.7, 6);
    l = run(l, [[650, false]]);
    expect(l).toMatchObject({ phase: "live", left: 50 });
    expect(advance(l, 50, false).phase).toBe("fading");
  });

  test("a toast without a timeout never ages and reads as full", () => {
    for (const t of [undefined, 0, -5]) {
      const l = startLife(t);
      expect(advance(l, 1e9, false)).toEqual(l);
      expect(fraction(l)).toBe(1);
      expect(ticking(l)).toBe(false);
    }
  });

  test("touching a fading toast rescues it: the fade is undone and it never expires", () => {
    let l = advance(startLife(500), 600, false);
    expect(l.phase).toBe("fading");
    l = touch(l);
    expect(l.phase).toBe("sticky");
    expect(advance(l, 1e9, false)).toEqual(l);
    expect(advance(l, 1e9, true)).toEqual(l);
    expect(fraction(l)).toBe(0);
    expect(ticking(l)).toBe(false);
  });

  test("touching a live toast changes nothing: the held stack already paused it", () => {
    const l = startLife(500);
    expect(touch(l)).toEqual(l);
  });

  test("a fading toast keeps fading while the stack is held, until it is touched", () => {
    const l = advance(startLife(500), 500, false);
    expect(advance(l, FADE_MS, true).phase).toBe("gone");
  });

  test("a dismissed toast does not come back: touching it does nothing, and a gone toast stays gone", () => {
    const closing = closeLife(startLife(500));
    expect(closing.phase).toBe("closing");
    expect(touch(closing)).toEqual(closing);
    expect(advance(closing, 1e9, false)).toEqual(closing);
    const gone = advance(advance(startLife(10), 10, false), FADE_MS, false);
    expect(gone.phase).toBe("gone");
    expect(closeLife(gone)).toEqual(gone);
  });

  test("only a countdown that can end or a fade that can finish needs the clock", () => {
    expect(ticking(startLife(2000))).toBe(true);
    expect(ticking(advance(startLife(10), 10, false))).toBe(true);
    expect(ticking(closeLife(startLife(2000)))).toBe(false);
  });
});
