// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dock_genie.ts - P-FLEET.MIN1 (ADR-0741): the Fleet dock pours into its status-bar pill on
// Minimize and grows back out of it on restore, like a macOS window going to the Dock.
//
//   - genieAllowed : pure gate. Never under OS reduced motion; never while CPU or memory is at or above
//                    GENIE_MAX_LOAD_PCT (a busy machine gets the instant swap). Unknown load never blocks.
//   - genieFrames  : pure keyframes from the dock's box to the pill's box. The bottom edge narrows toward the
//                    pill first (the funnel), then the whole box slides and shrinks into it.
//   - genie        : the thin Web Animations runner. One animation per element; a new one cancels the old, so a
//                    restore clicked mid-minimize turns straight around.

export interface Box { left: number; top: number; width: number; height: number }
export interface MachineLoad { cpuPct: number | null; memPct: number | null }

/** At or above this CPU or memory percent the dock swaps instantly. */
export const GENIE_MAX_LOAD_PCT = 80;
/** Minimize runs a touch longer than restore: the pour reads better slow, the return should feel immediate. */
export const GENIE_OUT_MS = 460;
export const GENIE_IN_MS = 360;
/** The funnel's narrow end never gets thinner than this share of the dock, so a far-off pill never pinches the
 *  dock to a point. */
const MIN_SPOUT_PCT = 30;

export function genieAllowed(load: MachineLoad | null, reducedMotion: boolean): boolean {
  if (reducedMotion) return false;
  const high = (v: number | null): boolean => v !== null && Number.isFinite(v) && v >= GENIE_MAX_LOAD_PCT;
  return !(load && (high(load.cpuPct) || high(load.memPct)));
}

const r1 = (v: number): number => Math.round(v * 10) / 10;
const r4 = (v: number): number => Math.round(v * 10_000) / 10_000;

/** Keyframes that carry `from` (the dock) into `to` (the pill), transform-origin top-left. Null when either box
 *  has no size: there is nothing to animate from or into. */
export function genieFrames(from: Box, to: Box): Keyframe[] | null {
  if (!(from.width >= 1 && from.height >= 1 && to.width >= 1 && to.height >= 1)) return null;
  const dx = to.left - from.left, dy = to.top - from.top;
  const sx = to.width / from.width, sy = to.height / from.height;
  // The pill's span across the dock's width, in percent of the dock: where the funnel's spout points.
  const span = Math.max(MIN_SPOUT_PCT, ((to.width / from.width) * 100));
  const center = ((to.left + to.width / 2 - from.left) / from.width) * 100;
  const mid = Math.min(100 - span / 2, Math.max(span / 2, center));
  const l = r1(mid - span / 2), r = r1(mid + span / 2);
  const full = "polygon(0% 0%, 100% 0%, 100% 100%, 0% 100%)";
  const funnel = `polygon(0% 0%, 100% 0%, ${r}% 100%, ${l}% 100%)`;
  return [
    { offset: 0, transformOrigin: "0 0", transform: "translate(0px, 0px) scale(1, 1)", clipPath: full, opacity: 1, easing: "cubic-bezier(.55, 0, .8, .45)" },
    { offset: 0.42, transformOrigin: "0 0", transform: `translate(${r1(dx * 0.06)}px, ${r1(dy * 0.14)}px) scale(${r4(1 - (1 - sx) * 0.1)}, ${r4(1 - (1 - sy) * 0.18)})`, clipPath: funnel, opacity: 1, easing: "cubic-bezier(.35, 0, .2, 1)" },
    { offset: 1, transformOrigin: "0 0", transform: `translate(${r1(dx)}px, ${r1(dy)}px) scale(${r4(sx)}, ${r4(sy)})`, clipPath: full, opacity: 0.15 },
  ];
}

const running = new WeakMap<HTMLElement, Animation>();

/** Run the genie on `el` toward (`out`) or back from (`in`) the pill box `to`. `done` runs once the animation
 *  ends, or at once when there is nothing to animate (not allowed, no box, no Web Animations). A newer call on the
 *  same element cancels this one and its `done` never runs. */
export function genie(el: HTMLElement, to: Box | null, dir: "out" | "in", allowed: boolean, done?: () => void): void {
  running.get(el)?.cancel();
  const frames = allowed && to && typeof el.animate === "function" ? genieFrames(el.getBoundingClientRect(), to) : null;
  if (!frames) { done?.(); return; }
  el.classList.add("genie-anim");
  const anim = el.animate(frames, { duration: dir === "out" ? GENIE_OUT_MS : GENIE_IN_MS, direction: dir === "out" ? "normal" : "reverse", fill: "both" });
  running.set(el, anim);
  const settle = (): void => {
    if (running.get(el) === anim) running.delete(el);
    el.classList.remove("genie-anim");
  };
  anim.oncancel = settle;
  anim.onfinish = () => {
    settle();
    done?.(); // first, so a minimized dock is hidden before its fill is dropped and it never flashes back
    anim.cancel();
  };
}
