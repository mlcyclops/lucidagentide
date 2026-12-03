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
import type { KgwStationId } from "./kgw_interact.ts";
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

export type KgwCabinStyle = "florida" | "ozarks" | "island";

/** The kinds of surface an item can be set on inside the cabin (an invisible horizontal plane per surface). */
export type KgwSurfaceKind = "floor" | "table" | "shelf" | "mantle" | "sill" | "counter" | "bench";

/** The agent's home. Origin: the center of the footprint at ground level. Front (+Z): the door and the porch. */
export interface KgwCabin extends KgwPart {
  readonly style: KgwCabinStyle;
  /** The interior floor height above the ground (the cabin stands on piers or a stone footing). */
  readonly floorY: number;
  /** The walkable rectangle around the main room and the workshop wing (inside their walls, a body's radius in). */
  readonly bounds: KgwBox;
  /** Furniture footprints the avatar walks around (beds, tables, the stove, the chest...) and the wall between the main
   *  room and the workshop wing, so the only way between them is the doorway. */
  readonly colliders: readonly KgwBox[];
  /** Invisible horizontal placement planes (MeshBasicMaterial({ visible: false }) so they still raycast), each with
   *  `userData.kgwSurface: KgwSurfaceKind`. Their world y is the height an item rests at. */
  readonly surfaces: readonly THREE.Mesh[];
  /** Just inside the door and on the porch at the top of the steps (cabin-local, y at the floor). */
  readonly doorInside: THREE.Vector3;
  readonly porchSpot: THREE.Vector3;
  /** P-WORLDS.KG3: the threshold of the workshop wing's doorway, seen through the opening from both rooms (cabin-local,
   *  y at the floor). */
  readonly wingDoor: THREE.Vector3;
  /** The Chest of Wonders (pickable: every mesh under it carries `userData.kgwChest = true`). */
  readonly chest: THREE.Object3D;
  /** Hide the roof, the front wall and the porch roof so a camera above the front sees into the room (the "doll
   *  house" cut). Off puts them back. */
  setCutaway(on: boolean): void;
  /** The lid opens (true) or closes; animated in update(). */
  setChestOpen(open: boolean): void;
  /** 0..1, how full the chest is: a warm glow through the keyhole and the lid seam. */
  setChestGlow(level: number): void;
  /** Interactable stations: every mesh under `obj` carries userData.kgwStation = id; `stand` is where the avatar stands to
   *  use it (cabin-local, y at the floor) and `face` the yaw it faces there. */
  readonly stations: readonly { id: KgwStationId; obj: THREE.Object3D; stand: THREE.Vector3; face: number }[];
  /** The wall frames (frame-1..3 and the digital frame): the picture plane mesh, its aspect (w/h) and the pixel size a
   *  picture for it is made at. KG5 sets their textures; empty now (a soft canvas-colored backing). */
  readonly frames: readonly { id: KgwStationId; plane: THREE.Mesh; aspect: number; px: { w: number; h: number } }[];
  /** The wall bell swings and its clapper rings (animated in update(); ~1.6 s, damped). */
  ringBell(): void;
  /** How many times the bell has been rung since the cabin was built (the demo probe reads it). */
  rings(): number;
  /** The idea loom's glowing threads take the user's hue (a CSS color). */
  setHue(hue: string): void;
  /** P-WORLDS.KG17 (ADR-0732): by day the windows show only a faint warm room behind the glass; by night they glow. */
  setDaylight(day: boolean): void;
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
