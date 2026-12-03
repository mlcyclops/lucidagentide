// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/toast_stack.ts - P-TOAST.2: the pure rules behind LUCID's toast stack (ui.ts draws it).
//   Layout: newest toast on top. Collapsed, older toasts tuck behind the newest and peek out PEEK px each, a little
//   smaller and dimmer, three at most; hovering or focusing the stack lays every toast out in a column with a GAP
//   between them, each at its own MEASURED height (toasts differ in height). The caller applies a slot with
//   transforms only (translate and scale), so a toast is never re-laid-out while it moves.
//   Life: a toast counts down, fades for FADE_MS, then goes. Hover pauses the countdown. A toast the pointer (or
//   keyboard focus) reaches while it fades is rescued: the fade is undone and it stays until the user dismisses it.
// No DOM here: heights and elapsed milliseconds come in, positions and phases come out.

/** At most this many toasts are alive; the oldest is dropped when another arrives. */
export const MAX_ALIVE = 5;
/** Collapsed, this many older toasts show behind the newest; the rest wait invisible in the last slot. */
export const MAX_PEEK = 3;
/** Space between toasts in the expanded column. */
export const GAP = 10;
/** Collapsed, each older toast's bottom edge shows this far below the one in front of it. */
export const PEEK = 9;
/** Each step back is this much smaller and this much dimmer. */
export const SCALE_STEP = 0.05;
export const DIM_STEP = 0.2;
/** Room around a toast that its clip leaves for the glow and shadow. */
export const GLOW_PAD = 28;
/** An expired toast fades this long before it goes (long enough to reach for it). */
export const FADE_MS = 700;
/** A dismissed toast fades this long. */
export const CLOSE_MS = 220;
/** The countdown's clock. */
export const TICK_MS = 100;

/** Where one toast sits. `y` is its top edge below the stack's top, `scale` is taken about its top center. `clip` is
 *  the clip-path's bottom inset in px: positive cuts the toast's own bottom (a tall toast tucked behind a short one),
 *  0 trims the glow below a tucked toast, -GLOW_PAD leaves the glow of a toast in the open. */
export interface Slot { y: number; scale: number; opacity: number; clip: number; hidden: boolean }

const open = (y: number): Slot => ({ y, scale: 1, opacity: 1, clip: -GLOW_PAD, hidden: false });

/** `heights[0]` is the newest toast. Older ones sit behind it so each shows PEEK px more than the one before. A toast
 *  taller than the newest is cut to the newest's height, so nothing but its edge ever shows below the front card. */
export function collapsedSlots(heights: readonly number[]): Slot[] {
  const front = heights[0] ?? 0;
  return heights.map((h, i) => {
    if (i === 0) return open(0);
    const depth = Math.min(i, MAX_PEEK);
    const scale = 1 - SCALE_STEP * depth;
    const shown = Math.min(h, front);
    const hidden = i > MAX_PEEK;
    return { y: front + PEEK * depth - shown * scale, scale, opacity: hidden ? 0 : 1 - DIM_STEP * depth, clip: Math.max(0, h - front), hidden };
  });
}

/** Every toast in one column, GAP apart, from each toast's own height. When the column would run past `avail` px,
 *  the toasts that do not fit tuck behind the last one that does, like the collapsed stack. */
export function expandedSlots(heights: readonly number[], avail = Infinity): Slot[] {
  const slots: Slot[] = [];
  let bottom = 0;
  for (const h of heights) {
    const top = slots.length ? bottom + GAP : 0;
    if (slots.length && top + h > avail) break;
    slots.push(open(top));
    bottom = top + h;
  }
  const last = slots.length - 1;
  if (last >= 0 && slots.length < heights.length) {
    const tucked = collapsedSlots(heights.slice(last));
    for (let j = 1; j < tucked.length; j++) slots.push({ ...tucked[j]!, y: slots[last]!.y + tucked[j]!.y });
  }
  return slots;
}

/** How many of the oldest toasts to drop so `alive` fits MAX_ALIVE. */
export function overflow(alive: number): number {
  return Math.max(0, alive - MAX_ALIVE);
}

export type Phase = "live" | "fading" | "sticky" | "closing" | "gone";

/** One toast's life. `total` is Infinity for a toast without a timeout. `left` counts the timeout down; `fade` counts
 *  the fade down once `left` is spent. */
export interface Life { phase: Phase; total: number; left: number; fade: number }

export function startLife(timeout: number | undefined): Life {
  const total = timeout !== undefined && timeout > 0 ? timeout : Infinity;
  return { phase: "live", total, left: total, fade: FADE_MS };
}

/** `dt` ms went by. While the stack is `held` (hovered or focused) a live toast's countdown stands still, and
 *  resumes from what is left. A toast already fading keeps fading: its time is spent, and only reaching it
 *  (`touch`) saves it. A sticky or closing toast does not age. */
export function advance(life: Life, dt: number, held: boolean): Life {
  if (life.phase === "live") {
    if (held || life.total === Infinity) return life;
    const left = life.left - dt;
    if (left > 0) return { ...life, left };
    const fade = life.fade + left; // the overshoot already counts as fade
    return fade > 0 ? { ...life, phase: "fading", left: 0, fade } : { ...life, phase: "gone", left: 0, fade: 0 };
  }
  if (life.phase === "fading") {
    const fade = life.fade - dt;
    return fade > 0 ? { ...life, fade } : { ...life, phase: "gone", fade: 0 };
  }
  return life;
}

/** The pointer or keyboard focus reached this toast: a fading one is rescued and stays until dismissed. */
export function touch(life: Life): Life {
  return life.phase === "fading" ? { ...life, phase: "sticky", fade: FADE_MS } : life;
}

/** The user (or the cap) dismissed it. A gone toast stays gone. */
export function closeLife(life: Life): Life {
  return life.phase === "gone" || life.phase === "closing" ? life : { ...life, phase: "closing" };
}

/** The time left as a 0..1 fraction, for the progress hairline. A toast without a timeout reads full. */
export function fraction(life: Life): number {
  if (life.phase !== "live") return 0;
  return life.total === Infinity ? 1 : Math.min(1, Math.max(0, life.left / life.total));
}

/** Whether this toast needs the clock: a countdown that can run out, or a fade that can finish. */
export function ticking(life: Life): boolean {
  return (life.phase === "live" && life.total !== Infinity) || life.phase === "fading";
}
