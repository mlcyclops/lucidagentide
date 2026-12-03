// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_camp_types.ts - P-WORLDS.KG16 (ADR-0721): the shapes the camp's modules share, so each one can
// be built on its own. Food kept for the fire (the larder) comes from fishing (kgw_fishing.ts) and hunting
// (kgw_hunt.ts); the cooking rules (kgw_cook.ts) turn it on the spit, the spit (kgw_spit.ts) draws it; the hunting
// rules (kgw_hunt_model.ts) move the animals and the arrows, the hunting graphics (kgw_hunt_gfx.ts, kgw_animals.ts)
// draw them. Binding contract: docs/specs/kgw-kg16-camp.md.
//
// Units: meters and seconds, +Y up, the grove's ground at y 0. A heading `yaw` faces (sin yaw, 0, cos yaw): yaw 0 is
// +Z, the way every model faces when built. Types only: nothing here runs.

import type { FishStyle } from "./kgw_fishing_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";

export type Vec3 = readonly [number, number, number];

// ------------------------------------------------------------------------------------------------ the larder

export type FoodKind = "fish" | "game";
export type GameSpecies = "deer" | "turkey" | "rabbit" | "boar" | "fowl";

/** One thing kept for the fire. */
export interface LarderItem {
  /** "k" + base36, unique within the larder. */
  readonly id: string;
  readonly kind: FoodKind;
  /** A FishSpecies id (kind "fish"; monsters are never kept) or a GameSpecies (kind "game"). */
  readonly species: string;
  /** What the player reads: "Largemouth bass", "Wild turkey". */
  readonly name: string;
  /** Its weight (lb), > 0. */
  readonly lb: number;
  readonly rarity: KgwRarity;
  /** The place it came from. */
  readonly style: FishStyle;
  /** When it was kept (ms since the epoch). */
  readonly at: number;
}

// ------------------------------------------------------------------------------------------------ cooking

/** Doneness is tracked in this many sectors around the spit's axis. */
export const COOK_SECTORS = 8;

export type CookGrade = "raw" | "rare" | "done" | "perfect" | "charred";

/** What the spit draws each frame (kgw_cook's state, read by kgw_spit). */
export interface SpitView {
  /** On the spit, or null (an empty spit). */
  readonly food: LarderItem | null;
  /** The spit's turn about its axis (rad), increasing as it turns. */
  readonly angle: number;
  /** COOK_SECTORS doses: 0 raw, 1 done, 1.6 and up charred. Sector k is centered at k * 2 pi / COOK_SECTORS in the
   *  food's own frame, measured about the spit's axis from the food's top (+Y when angle is 0) toward +Z. */
  readonly sectors: readonly number[];
  /** The spit rests on its upper notch (farther from the coals, slower and gentler). */
  readonly raised: boolean;
  /** 0..1 how hard it sizzles (drips, steam, the sound). */
  readonly sizzle: number;
  /** 0..1 a flare-up licking at the food. */
  readonly flare: number;
  /** The fire is lit. */
  readonly lit: boolean;
}

// ------------------------------------------------------------------------------------------------ hunting

export type AnimalState = "graze" | "walk" | "alert" | "flee" | "down" | "gone";

/** One animal as the hunting rules hold it and the graphics draw it. Its body is a capsule (GAME_BODY). */
export interface AnimalView {
  readonly id: number;
  readonly species: GameSpecies;
  readonly x: number;
  readonly z: number;
  readonly yaw: number;
  readonly state: AnimalState;
  /** Ground speed now (m/s). */
  readonly speed: number;
  /** Seconds in this state. */
  readonly t: number;
  readonly lb: number;
  /** Size against the species' nominal body (GAME_BODY), 0.8..1.25. */
  readonly scale: number;
}

export type ArrowState = "fly" | "stuck" | "hit";

export interface ArrowView {
  readonly id: number;
  readonly x: number; readonly y: number; readonly z: number;
  /** Velocity (m/s); a stuck arrow keeps the direction it flew in. */
  readonly vx: number; readonly vy: number; readonly vz: number;
  readonly state: ArrowState;
  /** Seconds in this state (a stuck or hit arrow fades out after ARROW_FADE_S). */
  readonly t: number;
  /** The animal it hit, else null. */
  readonly animal: number | null;
}

/** Everything the hunting graphics draw in a frame. */
export interface HuntView {
  readonly animals: readonly AnimalView[];
  readonly arrows: readonly ArrowView[];
  /** 0..1 how far the bow is drawn. */
  readonly draw: number;
  /** The aim (origin at the bow, unit direction), or null when not aiming. */
  readonly aim: { readonly origin: Vec3; readonly dir: Vec3 } | null;
  /** The animal the easy aim has locked on, else null (the graphics ring it). */
  readonly target: number | null;
  /** The arrow's predicted path as x, y, z triples (empty when the path guide is off or not drawing). */
  readonly path: readonly number[];
}

/** A species' nominal body, for the hit test and the model alike: a horizontal capsule along the heading, centered
 *  at height `cy`, from -half to +half along the body, radius `r`; plus the head sphere at (`hz` forward, `hy` up)
 *  radius `hr`. `len` and `height` are the overall size the model is built to. */
export interface GameBody { readonly cy: number; readonly half: number; readonly r: number; readonly hz: number; readonly hy: number; readonly hr: number; readonly len: number; readonly height: number }

export const GAME_BODY: Readonly<Record<GameSpecies, GameBody>> = Object.freeze({
  deer: { cy: 0.95, half: 0.42, r: 0.3, hz: 0.78, hy: 1.42, hr: 0.18, len: 1.7, height: 1.75 },
  turkey: { cy: 0.48, half: 0.16, r: 0.24, hz: 0.24, hy: 0.86, hr: 0.09, len: 0.95, height: 1.0 },
  rabbit: { cy: 0.15, half: 0.1, r: 0.12, hz: 0.18, hy: 0.24, hr: 0.08, len: 0.45, height: 0.42 },
  boar: { cy: 0.52, half: 0.4, r: 0.3, hz: 0.66, hy: 0.55, hr: 0.2, len: 1.45, height: 0.85 },
  fowl: { cy: 0.3, half: 0.1, r: 0.15, hz: 0.16, hy: 0.52, hr: 0.07, len: 0.55, height: 0.62 },
});

/** Where the animals live: a disk behind the house, clipped by what the avatar could stand on. */
export interface HuntArea {
  readonly cx: number;
  readonly cz: number;
  readonly r: number;
  /** Open ground for a body of radius r at (x, z) (no water, trunk, house or fire pit). */
  canStand(x: number, z: number, r: number): boolean;
}
