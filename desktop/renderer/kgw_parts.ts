// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_parts.ts - P-WORLDS.KG1 (ADR-0705): the shapes the Knowledge World's art modules hand the
// scene (kgw_scene.ts). The cabin (kgw_cabin.ts), the gators (kgw_gators.ts) and the collectible props
// (kgw_props.ts) are built with the same kit every Lucid Agent World uses (viz_world_kit.createWorldHost().kit:
// toon materials, ink outlines, rounded boxes, merged geometry, canvas textures), so the grove, the cabin and the
// figures borrowed from installed worlds share one finish.
//
// Units: the avatar (any world figure) is kit.FIGURE_HEIGHT (1.1) tall, feet at y 0. +Y up. The cabin's front, its
// door and porch face +Z, toward the lake.

import type * as THREE from "three";
import type { PerfTier } from "./perf_tier.ts";

/** Something the scene adds once, ticks every frame and disposes with itself. Every geometry, material and texture
 *  it made is freed by dispose(). update() is allocation free. */
export interface KgwPart {
  readonly group: THREE.Group;
  update(tSec: number, dt: number, motion: boolean): void;
  dispose(): void;
}

/** An axis-aligned footprint on the cabin floor, in cabin-local x/z. */
export interface KgwBox { minX: number; maxX: number; minZ: number; maxZ: number }

export type KgwCabinStyle = "florida" | "ozarks";

/** The kinds of surface an item can be set on inside the cabin (an invisible horizontal plane per surface). */
export type KgwSurfaceKind = "floor" | "table" | "shelf" | "mantle" | "sill" | "counter" | "bench";

/** The agent's home. Origin: the center of the footprint at ground level. Front (+Z): the door and the porch. */
export interface KgwCabin extends KgwPart {
  readonly style: KgwCabinStyle;
  /** The interior floor height above the ground (the cabin stands on piers or a stone footing). */
  readonly floorY: number;
  /** The walkable interior rectangle (inside the walls, a body's radius in). */
  readonly bounds: KgwBox;
  /** Furniture footprints the avatar walks around (beds, tables, the stove, the chest...). */
  readonly colliders: readonly KgwBox[];
  /** Invisible horizontal placement planes (MeshBasicMaterial({ visible: false }) so they still raycast), each with
   *  `userData.kgwSurface: KgwSurfaceKind`. Their world y is the height an item rests at. */
  readonly surfaces: readonly THREE.Mesh[];
  /** Just inside the door and on the porch at the top of the steps (cabin-local, y at the floor). */
  readonly doorInside: THREE.Vector3;
  readonly porchSpot: THREE.Vector3;
  /** The Chest of Wonders (pickable: every mesh under it carries `userData.kgwChest = true`). */
  readonly chest: THREE.Object3D;
  /** Hide the roof, the front wall and the porch roof so a camera above the front sees into the room (the "doll
   *  house" cut). Off puts them back. */
  setCutaway(on: boolean): void;
  /** The lid opens (true) or closes; animated in update(). */
  setChestOpen(open: boolean): void;
  /** 0..1, how full the chest is: a warm glow through the keyhole and the lid seam. */
  setChestGlow(level: number): void;
}

export interface KgwCabinOptions { style: KgwCabinStyle; tier: PerfTier }

/** The lake as an ellipse on the ground plane (world x/z). */
export interface KgwLake { cx: number; cz: number; rx: number; rz: number }

export interface KgwGatorOptions {
  tier: PerfTier;
  /** How many wade the lake (1 to 6). */
  count: number;
  lake: KgwLake;
  /** The water surface height. */
  waterY: number;
  seed: number;
}

export type KgwRarity = "common" | "uncommon" | "rare" | "legendary";
export type KgwPropTheme = "lake" | "cabin" | "forest" | "night" | "curio" | "knowledge";

/** One built-in collectible. `id`: [a-z0-9-], unique and stable forever (saved collections name it). */
export interface KgwPropDef {
  readonly id: string;
  /** Title case, one line ("Mason Jar Lantern"). */
  readonly label: string;
  /** One short sentence for the Chest of Wonders card, no em dashes. */
  readonly blurb: string;
  readonly rarity: KgwRarity;
  readonly theme: KgwPropTheme;
}

export interface KgwPropOptions { tier: PerfTier }
