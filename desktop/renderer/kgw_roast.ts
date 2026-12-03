// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_roast.ts - P-WORLDS.KG18 (ADR-0733): the roast left on the spit. Pure: no DOM, no three.
//
// Once food is on the spit it stays there until it is taken off: the cook panel can close ("Leave it roasting") and the
// roast keeps going on the world's clock while the avatar walks off, goes indoors, fishes or plays the harmonica. Left
// alone nobody holds Turn or Raise, so roastAlone steps it by kgw_cook's own rules with that input: "Turn it for me"
// keeps turning it evenly; turned by hand, the side over the coals keeps browning and can char, and the flare-ups keep
// coming. The same timeline gives the same roast whether the panel is open or not.
//
// roastStatus reads it for the label over the spit and the HUD chip: the stage (raw, rare, done, perfect, burning when
// a side passed BURN_WARN, charred), the percent to the perfect window (the least done side against PERFECT_LO) and the
// risk of charring. nextCue says when to nudge: once on entering the perfect window, once when it starts to burn.
// labelAlpha fades the label with distance (shown within LABEL_NEAR, gone past LABEL_FAR); earGain the sizzle.
//
// The roast is saved under ROAST_KEY (the larder id of its food, the turn, the doses, the flare clock and the cues
// already given) and resumed when the world opens again. It waits while the world is closed (nothing roasts with nobody
// there), and the fire pit is out when the world opens, so it carries on once the fire is lit.
//
// roastAlone, roastStatus and nextCue run every frame: they change their arguments in place and allocate nothing.

import { COOK_SECTORS } from "./kgw_camp_types.ts";
import {
  BURN_WARN, CHAR_OVER, DT_MAX, FLARE_MAX, FLARE_MIN, gradeOf, newCook, PERFECT_HI, PERFECT_LO, stepCook,
  type CookState, type LarderSave,
} from "./kgw_cook.ts";
import type { Rand } from "./kgw_fishing_model.ts";

export const ROAST_KEY = "lucid.kgw.roast.v1";

/** What the label and the chip say about it: kgw_cook's grades, plus "burning" (a side past BURN_WARN, not yet charred). */
export type RoastStage = "raw" | "rare" | "done" | "perfect" | "burning" | "charred";
export type RoastCue = "perfect" | "burning";

/** The nudges already given for this roast. */
export interface RoastCues { perfect: boolean; burning: boolean }

export interface RoastStatus {
  stage: RoastStage;
  /** 0..100: the least done side against the perfect window's floor (100 once every side is in it). */
  pct: number;
  /** 0..1: how far the most done side is from the window's top (0) to charred (1). */
  risk: number;
  min: number;
  max: number;
  mean: number;
}

export interface RoastSave {
  readonly v: 1;
  /** The larder id of the food on the spit. */
  readonly food: string;
  readonly manual: boolean;
  readonly t: number;
  readonly angle: number;
  readonly sectors: readonly number[];
  readonly nextFlare: number;
  readonly flares: number;
  readonly cues: Readonly<RoastCues>;
}

/** Where the label over the spit goes (client px, `on` when in front of the camera and on the canvas) and how far the
 *  avatar and the camera are from the fire pit's middle (m; Infinity in the Cabin): the scene's roastSight(). */
export interface RoastSight { x: number; y: number; on: boolean; avatar: number; camera: number; seated: boolean }

/** The label shows in full within LABEL_NEAR (m) of the fire and fades out by LABEL_FAR. */
export const LABEL_NEAR = 4.5;
export const LABEL_FAR = 7;
/** E checks the roast within this of the fire pit's middle (the seats are 2.1 m out, a walk there ends 2.9 m out). */
export const CHECK_R = 3.8;
/** The sizzle is heard out to about this far (m). */
const EAR_FAR = 16;
/** The longest span roastAlone takes in one call (s); longer is cut to this. */
export const CATCHUP_MAX = 600;
/** Doses past this, a turn count past this, or a time past this are junk in a save. */
const DOSE_MAX = 10;
const ANGLE_MAX = 1e7;
const T_MAX = 1e6;
const FOOD_RE = /^k[0-9a-z]{1,12}$/;

const clamp01 = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : x);
const fin = (x: unknown, lo: number, hi: number): x is number => typeof x === "number" && Number.isFinite(x) && x >= lo && x <= hi;

/** Nobody at the spit: no Turn, no Raise (reused). */
const ALONE = { lit: false, turn: false, raised: false };

/** Step a roast left alone by dt seconds (at most CATCHUP_MAX), in kgw_cook's steps; returns the same state. */
export function roastAlone(s: CookState, dt: number, lit: boolean, rand: Rand): CookState {
  ALONE.lit = lit;
  let left = Number.isFinite(dt) && dt > 0 ? Math.min(dt, CATCHUP_MAX) : 0;
  while (left > 1e-9) {
    const d = left > DT_MAX ? DT_MAX : left;
    left -= d;
    stepCook(s, d, ALONE, rand);
  }
  return s;
}

/** How the roast is doing; `out` (optional) is filled and returned so a per-frame caller allocates nothing. */
export function roastStatus(s: CookState, out?: RoastStatus): RoastStatus {
  let min = Infinity, max = -Infinity, sum = 0;
  for (let k = 0; k < COOK_SECTORS; k++) {
    const v = s.sectors[k]!;
    if (v < min) min = v;
    if (v > max) max = v;
    sum += v;
  }
  const o: RoastStatus = out ?? { stage: "raw", pct: 0, risk: 0, min: 0, max: 0, mean: 0 };
  o.min = min;
  o.max = max;
  o.mean = sum / COOK_SECTORS;
  o.pct = Math.round(100 * clamp01(min / PERFECT_LO));
  o.risk = clamp01((max - PERFECT_HI) / (CHAR_OVER - PERFECT_HI));
  const g = gradeOf(min, max);
  o.stage = g === "charred" ? "charred" : max > BURN_WARN ? "burning" : g;
  return o;
}

/** The nudge due now, once each per roast: "perfect" on entering the window, "burning" when a side starts to burn
 *  (after that no "perfect" comes). Marks it given in `c`. */
export function nextCue(c: RoastCues, st: RoastStatus): RoastCue | null {
  if (!c.burning && (st.stage === "burning" || st.stage === "charred")) {
    c.burning = true;
    c.perfect = true;
    return "burning";
  }
  if (!c.perfect && st.stage === "perfect") {
    c.perfect = true;
    return "perfect";
  }
  return null;
}

/** The label's opacity at `d` meters from the fire: 1 within LABEL_NEAR, 0 past LABEL_FAR. */
export const labelAlpha = (d: number): number => (Number.isFinite(d) ? clamp01((LABEL_FAR - d) / (LABEL_FAR - LABEL_NEAR)) : 0);

/** The sizzle's loudness at `d` meters from the fire: full by the fire, gone by about EAR_FAR. */
export function earGain(d: number): number {
  if (!Number.isFinite(d)) return 0;
  const g = clamp01(1.15 - d / EAR_FAR);
  return g * g;
}

/** The roast as saved. */
export function roastSave(s: CookState, cues: Readonly<RoastCues>): RoastSave {
  return {
    v: 1, food: s.food.id, manual: s.manual, t: s.t, angle: s.angle, sectors: s.sectors.slice(0, COOK_SECTORS),
    nextFlare: s.nextFlare, flares: s.flares, cues: { perfect: cues.perfect, burning: cues.burning },
  };
}

/** A stored roast (an object or its JSON), or null when there is none or it is off. Missing flare clock, flare count or
 *  cues take their defaults (never throws). */
export function parseRoast(raw: unknown): RoastSave | null {
  let v: unknown = raw;
  if (typeof v === "string") {
    try { v = JSON.parse(v); } catch { return null; }
  }
  if (!v || typeof v !== "object") return null;
  const o = v as Record<string, unknown>;
  if (o.v !== 1 || typeof o.food !== "string" || !FOOD_RE.test(o.food) || typeof o.manual !== "boolean") return null;
  if (!fin(o.t, 0, T_MAX) || !fin(o.angle, -ANGLE_MAX, ANGLE_MAX)) return null;
  const sec = o.sectors;
  if (!Array.isArray(sec) || sec.length !== COOK_SECTORS || !sec.every((x) => fin(x, 0, DOSE_MAX))) return null;
  const nextFlare = fin(o.nextFlare, 0, FLARE_MAX) ? o.nextFlare : (FLARE_MIN + FLARE_MAX) / 2;
  const flares = fin(o.flares, 0, 1e6) && Number.isInteger(o.flares) ? o.flares : 0;
  const c = o.cues && typeof o.cues === "object" ? (o.cues as Record<string, unknown>) : {};
  return {
    v: 1, food: o.food, manual: o.manual, t: o.t, angle: o.angle, sectors: (sec as number[]).slice(), nextFlare, flares,
    cues: { perfect: c.perfect === true, burning: c.burning === true },
  };
}

/** The saved roast back on the spit, or null when its food is no longer in the larder. Off the fire meanwhile: no
 *  flare-up burning, not raised, not sizzling. */
export function resumeRoast(save: RoastSave, larder: LarderSave): CookState | null {
  const food = larder.items.find((i) => i.id === save.food);
  if (!food) return null;
  const s = newCook(food, { manual: save.manual });
  s.t = save.t;
  s.angle = save.angle;
  for (let k = 0; k < COOK_SECTORS; k++) s.sectors[k] = save.sectors[k]!;
  s.nextFlare = save.nextFlare;
  s.flares = save.flares;
  return s;
}
