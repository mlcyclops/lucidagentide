// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG1 (ADR-0705): the agent's cabin in the Knowledge World, a Florida
// cracker cabin on piers or an Ozarks log cabin on a stone footing. Both styles share one floor plan, so the
// placement surfaces, the colliders, the door and the porch line up whatever the style; only the shell, the hearth
// and the porch dressing differ. Static parts are vertex-colored and merged per (parent, material), so the cabin is
// a few dozen draw calls; the cut-away parts (roof, front wall, porch roof) are their own groups, so setCutaway is a
// visibility flip.
//
// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG2 (ADR-0706): the shell and the furniture draw with one
// MeshStandardMaterial whose vertex color is the base tint; a per-vertex `aSurf` (the surface kind, plus a quarter
// step per grain axis) picks procedural object-space detail: boards, logs, stone, corrugated tin, cedar shakes,
// fabric and metal. Windows glow from inside, flames flicker per instance, and a warm bounce lifts the interior.
//
// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG3 (ADR-0709): a workshop wing on the +x side, through a doorway in the
// right wall between the bed and the table: the crafting table with its glowing idea loom, the workbench (anvil, vise,
// pegboard), a brass bell on a wall bracket, and the empty wall frames (three pictures and a digital one: one over the
// chest, where the main room has free wall, one beside the pegboard, two on the wing's left wall). Its static parts
// merge into the same buckets as the main room's; each station is a group whose meshes carry userData.kgwStation (the
// tables pick through invisible boxes, so they add no draw calls). The wing's front wall and roof cut away with the
// main room's.
//
// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG6 (ADR-0712): a third style, the Island beach house, on the same plan:
// weathered round pilings with a white lattice skirt, seafoam clapboard (a lap at the foot of every board) with
// crisp white trim, louvered turquoise shutters, a coral cottage door with a glazed upper half, a painted
// standing-seam roof (its own surface kind: pans, oil-canning and salt bloom), white porch railings, string lights,
// a hammock, two Adirondack chairs, a surfboard by the door and shells on the sill; inside, whitewashed shiplap,
// pale oak and rattan. The island parts merge into the same buckets; it adds two draw calls (the door's glass and
// the string lights' bulbs).
//
// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG10 (ADR-0715): a floor-standing rod rack (kgw_tackle_meshes.rackGeometry)
// on the wing's front wall between its window and the right corner; a station like the tables. Its mount (rack-local,
// rackSlot() coordinates) is returned so the scene can stand the user's rods in it with the cabin's own vertex-color
// material. The crate that stood in that corner now sits low under the right wall's window.
//
// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG11 (ADR-0716): the rack's loading side faces the front wall (cut away for
// the Cabin's camera), so its rods lean away from that camera toward the ridge; headroom(lz) gives the roof's height
// over the leaning tips, and on the full tier a small warm lamp hangs on the rack's room side.
//
// Ported (MIT, license texts in THIRD-PARTY-NOTICES.md):
// - wood() from glsl-studies construction/lib/04_tongue_and_groove_boards.glsl, Copyright (c) 2026 Gökay Aydoğan, MIT.
// - wave() and the zinc spangle from glsl-studies construction/lib/06_lapped_corrugated_sheet.glsl, Copyright (c) 2026
//   Gökay Aydoğan, MIT.
// - the lit-room window gradient from threejs-sims-house-builder components/room-organizer/three/night-glow.ts,
//   Copyright (c) 2026 Bassem Chagra, MIT.
// - the flame and halo shaders from gremlin-church src/fx/Flames.js, Copyright (c) 2026 Token Gremlin, MIT.

import * as THREE from "three";
import { BUMP_GLSL, NOISE3_GLSL, NOISE_GLSL } from "./kgw_noise.ts";
import type { KgwStationId } from "./kgw_interact.ts";
import type { KgwBox, KgwCabin, KgwCabinOptions, KgwCabinStyle, KgwSurfaceKind } from "./kgw_parts.ts";
import { rackGeometry } from "./kgw_tackle_meshes.ts";
import type { WorldKit } from "./viz_world_api.ts";

/** The interior floor height above the ground (the piers or the stone footing). */
export const CABIN_FLOOR_Y = 0.55;

const F = CABIN_FLOOR_Y;
const HX = 3.5; // outer wall faces
const HZ = 2.7;
const IX = 3.3; // inner wall faces (walls 0.2 thick)
const IZ = 2.5;
const WT = F + 2.6; // wall top
const RY = WT + 2.0; // ridge, on the roof's underside line
const ROOF_A = Math.atan2(RY - WT, HZ);
const ROOF_TH = 0.1;
const ROOF_L = (HZ + 0.35) / Math.cos(ROOF_A); // slant length out to the 0.35 eave
const ROOF_HX = HX + 0.35;
const ROOF_TOP = RY + ROOF_TH / Math.cos(ROOF_A); // the roof skin's top line at the ridge
const POST_Z = 4.42;
const PR_K = 0.19; // porch roof pitch (rise per run)
const PR_Y0 = 2.88; // porch roof skin top at the front wall, tucked under the main eave
const PR_A = Math.atan(PR_K);
const PR_L = (4.7 - HZ) / Math.cos(PR_A);
const PR_TH = 0.08;
const PR_HX = 3.62;
const POST_TOP = PR_Y0 - (POST_Z - HZ) * PR_K - PR_TH / Math.cos(PR_A) - 0.14;
const DOOR_W = 1.0;
const DOOR_H = 2.0;
const WIN_W = 1.0;
const WIN_Y0 = F + 0.85;
const WIN_Y1 = F + 1.95;
const SILL_Y = F + 0.87;
const LOG_R = 0.14;
const INK = 0.014;
const CHEST_X = 0.55;
const CHEST_Z = -2.025;
const CHEST_OPEN = (100 * Math.PI) / 180;
const FIRE_X = -1.3;
const FIRE_I = 5;
const LAMP_I = 1.3;
const TABLE_X = 2.2;
const TABLE_Z = 1.3;
const TABLE_Y = F + 0.52;
const ROCKER_X = -2.2;
const ROCKER_Z = -0.6;
const ROCKER_YAW = Math.atan2(0.9, -1.0); // faces the fire
const PX = 1, NX = 2, PZ = 4, NZ = 8; // stone faces

// The workshop wing: 4.4 x 5.0 inside, from the main room's right wall (its outer face) out along +x, the same depth
// and floor; its walls stop lower and its roof pitches flatter, so where they meet its roof tucks under the main
// roof's overhang.
const WX1 = HX + 4.4; // the wing's inner right wall face
const WHX = WX1 + 0.2; // its outer right wall face
/** The wing's outer +x wall face (cabin-local): the ground keeps grass and roots off up to about here. */
export const CABIN_WING_X = WHX;
const WCX = (HX + WX1) / 2; // the wing's middle (inside)
const WTW = WT - 0.25; // the wing's wall top
const WRY = WTW + 1.45; // its ridge
const WROOF_A = Math.atan2(WRY - WTW, HZ);
const WROOF_L = (HZ + 0.35) / Math.cos(WROOF_A);
const WROOF_TOP = WRY + ROOF_TH / Math.cos(WROOF_A);
const WROOF_X0 = HX; // the wing roof runs from the main wall (under the main eave) out to a 0.35 overhang
const WROOF_X1 = WHX + 0.35;
const WDOOR_Z = -0.25; // the doorway's middle in the right wall, between the bed (z < -0.8) and the table (z > 0.38)
const CRAFT_X = 5.9; // the crafting table (1.4 x 0.8), loom on its back half
const CRAFT_Z = 0.75;
const CRAFT_Y = F + 0.8;
const BENCH_X = 5.7; // the workbench (2.0 x 0.7) against the wing's back wall
const BENCH_Y = F + 0.86;
const BELL_Z = -0.35; // on the wing's right wall
const BELL_Y = F + 1.98; // the hanging point
// P-WORLDS.KG10: the rod rack stands on the wing's front wall this far in from the right corner, right of the window
// (u = -z on the right wall puts that wall's window at z +1.3); the crate sits low under that window, before the bell
const RACK_X1 = 0.1;
const CRATE_X = WX1 - 0.27;
const CRATE_Z = 0.95;
const WLAMP_X = 4.2; // the wall lantern on the wing's back wall, left of the pegboard (a frame hangs right of it)
const WLAMP_Y = F + 1.78;
const WLAMP_Z = -IZ + 0.3;
const CANVAS = new THREE.Color(0xe8dfcc).multiplyScalar(0.5); // an empty frame's soft canvas, unlit

interface Palette {
  wall: number; batten: number; trim: number; lining: number; floor: number;
  wood: number; woodDark: number; woodLight: number; porch: number; door: number;
  roof: number; roofDark: number; curtain: number; curtainDark: number; cabinet: number;
  seat: number; cushion: number; plank: [number, number, number]; quilt: string[]; rug: string[];
}

const FLORIDA: Palette = {
  wall: 0xb9c6a6, batten: 0xc8d3b6, trim: 0xece7d8, lining: 0xc99a68, floor: 0xa8713f,
  wood: 0x8a5a34, woodDark: 0x5e3b22, woodLight: 0xb98a58, porch: 0x8e918a, door: 0x6c9ea6,
  roof: 0xb3c2cf, roofDark: 0x9aabb9, curtain: 0x8fb1cf, curtainDark: 0x7396b6, cabinet: 0xd8d2b4,
  seat: 0xc9a66b, cushion: 0xc0584a, plank: [30, 46, 47],
  quilt: ["#c8553f", "#e9c46a", "#7fa6c9", "#f4ede0", "#8fb07a", "#d98c6a"],
  rug: ["#7f9fb8", "#e7dcc3", "#c46a4a", "#8aa37a", "#d8b260", "#5f7f99"],
};

const OZARKS: Palette = {
  wall: 0x8b5a36, batten: 0xd6c8aa, trim: 0x4f311c, lining: 0x8b5a36, floor: 0x8a5733,
  wood: 0x7d4f2e, woodDark: 0x4f311c, woodLight: 0xa77a4c, porch: 0x7c5333, door: 0x6a4428,
  roof: 0x7a4c33, roofDark: 0x5e3826, curtain: 0xb3473a, curtainDark: 0x963a30, cabinet: 0x8a5c38,
  seat: 0xb08a5a, cushion: 0x3f6e8c, plank: [24, 40, 37],
  quilt: ["#a63a2e", "#d9a441", "#3f6e8c", "#efe6d2", "#6b8a4a", "#7a4a6a"],
  rug: ["#8c3b30", "#d8c7a0", "#4c6a7c", "#a58a4a", "#5f7a45", "#b5623f"],
};

// The beach house: seafoam clapboard (batten is the lap at each board's foot), white trim, whitewashed shiplap
// inside, pale oak, a coral door, a painted standing-seam roof, rattan seats.
const ISLAND: Palette = {
  wall: 0xa6d6c6, batten: 0x93c7b6, trim: 0xf6f3ea, lining: 0xebe7dc, floor: 0xcdb08a,
  wood: 0xb08a62, woodDark: 0x7e6248, woodLight: 0xdcc6a0, porch: 0xaab4b4, door: 0xee8a72,
  roof: 0xcfd8dc, roofDark: 0xb7c3c9, curtain: 0xf2efe6, curtainDark: 0xdcd6c8, cabinet: 0xe6efe9,
  seat: 0xc9a46a, cushion: 0x4fb3b6, plank: [36, 30, 67],
  quilt: ["#f4ede0", "#7fc6c4", "#ee8a72", "#f2d48a", "#5f9fc0", "#d9ece6"],
  rug: ["#d9c7a2", "#f1ead9", "#6fb3c0", "#c9b089", "#ee9a82", "#e9dfc7"],
};
const SHUTTER = 0x48aab0; // louvered shutters and one Adirondack chair
const SHUTTER_DARK = 0x1f4a4f; // the shadow behind louvers
const ADIRONDACK = 0xf2d48a;
const RATTAN_DARK = 0xa77d48;
const PILING = 0x8c8478;
const LATTICE_BACK = 0x101416; // the dark crawl space behind the lattice
const SURF = 0x6cc3d2;
const SHELL = 0xf1d6c2;
const SHELL_IN = 0xe8998a;
const STARFISH = 0xe07a50;
const TILE_W = 0xe9f0ee;
const TILE_B = 0x5d9fc2;
const ROPE = 0xd8c27a;

const IRON = 0x2c2c31;
const BRASS = 0xc9a24a;
const STONES = [0x9c958a, 0x857f76, 0xaaa294, 0x7b746c, 0x9b8a72];
const MORTAR = 0x8b8377;
const BOOKS = [0x8c2f2a, 0x2f4f6e, 0x4f6b35, 0x7a5a2a, 0x5a3a5e, 0xb98a3a, 0x2e2e3a, 0xa0522d];
const CHEST_WOOD = 0x8a5230;
const CHEST_CARVE = 0xb07a48;

// Surface kinds carried by `aSurf` (integer part; + 0.25 * grain axis, 0 x, 1 y, 2 z).
const K_PLAIN = 0;
const K_WOOD = 1;
const K_LOG = 2;
const K_STONE = 3;
const K_TIN = 4;
const K_SHAKE = 5;
const K_FABRIC = 6;
const K_METAL = 7;
const K_PAINT = 8; // painted boards, weathered outside
const K_SEAM = 9; // painted standing-seam metal (the island roof)

const EAVE_MAIN = ROOF_TOP - ROOF_L * Math.sin(ROOF_A);
const EAVE_PORCH = PR_Y0 - PR_L * Math.sin(PR_A);
const EAVE_WING = WROOF_TOP - WROOF_L * Math.sin(WROOF_A);

/** Palette hex -> surface kind, shared by every style (a style's own palette is set over it). */
const COMMON_KINDS: readonly (readonly [number, number])[] = [
  [IRON, K_METAL], [BRASS, K_METAL], [0x222226, K_METAL], [0x3a3a40, K_METAL], [0x55555c, K_METAL], [0x1c1c20, K_METAL],
  ...STONES.map((s) => [s, K_STONE] as const), [MORTAR, K_STONE], [0xa85a40, K_STONE], [0xcfc3ad, K_STONE], [0x9a4b38, K_STONE],
  [0x9a5a45, K_STONE], [0x6f6a63, K_STONE], [0x8a847b, K_STONE], [0x958e84, K_STONE], [0x1c1612, K_STONE], [0x2a221c, K_STONE],
  [0x151210, K_STONE], [CHEST_WOOD, K_WOOD], [CHEST_CARVE, K_WOOD], [0x5a3a24, K_LOG], [0x4a2f1e, K_LOG],
  ...BOOKS.map((b) => [b, K_FABRIC] as const), [0xe9e1cd, K_FABRIC], [0xf3eee2, K_FABRIC], [0xd8bd7a, K_FABRIC],
  [0xd8c27a, K_FABRIC], [0xe9dcc0, K_FABRIC], [0xc9b48a, K_FABRIC], [0x8fb07a, K_FABRIC],
];

function styleKinds(style: KgwCabinStyle, P: Palette): (readonly [number, number])[] {
  if (style === "island") {
    return [[P.wall, K_PAINT], [P.batten, K_PAINT], [P.trim, K_PAINT], [P.lining, K_PAINT], [P.floor, K_WOOD], [P.wood, K_WOOD],
      [P.woodDark, K_WOOD], [P.woodLight, K_WOOD], [P.porch, K_PAINT], [P.door, K_PAINT], [P.roof, K_SEAM], [P.roofDark, K_SEAM],
      [P.curtain, K_FABRIC], [P.curtainDark, K_FABRIC], [P.cabinet, K_PAINT], [P.seat, K_FABRIC], [P.cushion, K_FABRIC],
      [0x9ccfd3, K_PAINT], [SHUTTER, K_PAINT], [SHUTTER_DARK, K_PAINT], [ADIRONDACK, K_PAINT], [RATTAN_DARK, K_FABRIC],
      [PILING, K_LOG], [LATTICE_BACK, K_PLAIN], [SURF, K_PLAIN], [SHELL, K_PLAIN], [SHELL_IN, K_PLAIN], [STARFISH, K_PLAIN],
      [TILE_W, K_PLAIN], [TILE_B, K_PLAIN]];
  }
  return style === "florida"
    ? [[P.wall, K_PAINT], [P.batten, K_PAINT], [P.trim, K_PAINT], [P.lining, K_WOOD], [P.floor, K_WOOD], [P.wood, K_WOOD],
      [P.woodDark, K_WOOD], [P.woodLight, K_WOOD], [P.porch, K_WOOD], [P.door, K_PAINT], [P.roof, K_TIN], [P.roofDark, K_TIN],
      [P.curtain, K_FABRIC], [P.curtainDark, K_FABRIC], [P.cabinet, K_PAINT], [P.seat, K_FABRIC], [P.cushion, K_FABRIC],
      [0x9ccfd3, K_PAINT]]
    : [[P.wall, K_LOG], [P.batten, K_PLAIN], [P.trim, K_WOOD], [P.lining, K_LOG], [P.floor, K_WOOD], [P.wood, K_WOOD],
      [P.woodDark, K_WOOD], [P.woodLight, K_WOOD], [P.porch, K_WOOD], [P.door, K_WOOD], [P.roof, K_SHAKE], [P.roofDark, K_SHAKE],
      [P.curtain, K_FABRIC], [P.curtainDark, K_FABRIC], [P.cabinet, K_WOOD], [P.seat, K_FABRIC], [P.cushion, K_FABRIC],
      [0x7a5a3a, K_WOOD], [0x5e4430, K_WOOD], [0x8a6a4a, K_WOOD]];
}

const f4 = (v: number): string => v.toFixed(4);

/** Program defines: tier 0 minimal, 1 reduced, 2 full and up; detail 0 keeps only the interior warmth. */
function surfDefines(tier: number, detail: boolean): string {
  return `
#define KGW_TIER ${tier}
#define KGW_DETAIL ${detail ? 1 : 0}
#if KGW_TIER >= 2
#define KGW_OCT 4
#elif KGW_TIER == 1
#define KGW_OCT 2
#else
#define KGW_OCT 1
#endif
#define KGW_IX ${f4(IX)}
#define KGW_IZ ${f4(IZ)}
#define KGW_HZ ${f4(HZ)}
#define KGW_F ${f4(F)}
#define KGW_WT ${f4(WT)}
#define KGW_EAVE_MAIN ${f4(EAVE_MAIN)}
#define KGW_EAVE_PORCH ${f4(EAVE_PORCH)}
#define KGW_HX ${f4(HX)}
#define KGW_WX1 ${f4(WX1)}
#define KGW_WTW ${f4(WTW)}
#define KGW_EAVE_WING ${f4(EAVE_WING)}
#define KGW_WLAMP vec3(${f4(WLAMP_X)}, ${f4(WLAMP_Y)}, ${f4(WLAMP_Z)})
`;
}

const SURF_VERT_PARS = /* glsl */ `
attribute float aSurf;
uniform mat4 uKgwCabinInv;
varying vec3 vKgwObj;
varying vec3 vKgwObjN;
varying vec3 vKgwCab;
varying vec3 vKgwCabN;
varying vec2 vKgwUv;
varying float vKgwSurf;
`;

const SURF_VERT_MAIN = /* glsl */ `
#include <begin_vertex>
vKgwObj = transformed;
vKgwObjN = objectNormal;
vKgwUv = uv;
vKgwSurf = aSurf;
mat4 kgwToCab = uKgwCabinInv * modelMatrix;
vKgwCab = (kgwToCab * vec4(transformed, 1.0)).xyz;
vKgwCabN = mat3(kgwToCab) * objectNormal;
`;

const SURF_FRAG_PARS = /* glsl */ `
uniform float uKgwWarm;
uniform vec3 uKgwFire;
varying vec3 vKgwObj;
varying vec3 vKgwObjN;
varying vec3 vKgwCab;
varying vec3 vKgwCabN;
varying vec2 vKgwUv;
varying float vKgwSurf;
${NOISE_GLSL}
${NOISE3_GLSL}
${BUMP_GLSL}
float kgwComp(vec3 v, int i) { return i == 0 ? v.x : (i == 1 ? v.y : v.z); }
int kgwDom(vec3 n) { vec3 a = abs(n); return (a.x > a.y && a.x > a.z) ? 0 : (a.y > a.z ? 1 : 2); }
vec2 kgwProj(vec3 p, int d) { return d == 0 ? p.zy : (d == 1 ? p.xz : p.xy); }
float kgwGrainN(vec2 p) { return 0.58 * kgwNoise(p) + 0.29 * kgwNoise(p * 2.13 + 7.0) + 0.13 * kgwNoise(p * 4.43 - 3.0); }

void kgwKindRM(int kind, vec3 col, inout float rough, inout float metal) {
  if (kind == 1) rough = 0.65;
  else if (kind == 2) rough = 0.84;
  else if (kind == 3) rough = 0.9;
  else if (kind == 4) { rough = 0.35; metal = 0.75; }
  else if (kind == 5) rough = 0.9;
  else if (kind == 6) rough = 0.96;
  else if (kind == 7) { float b = smoothstep(0.12, 0.3, max(col.r, max(col.g, col.b))); rough = mix(0.6, 0.32, b); metal = mix(0.75, 0.95, b); }
  else if (kind == 8) rough = 0.72;
  else if (kind == 9) { rough = 0.48; metal = 0.35; }
  else rough = 0.78;
}

#if KGW_TIER > 0
// Ported from glsl-studies construction/lib/04_tongue_and_groove_boards.glsl wood(), Copyright (c) 2026 Gökay Aydoğan,
// MIT. g.x follows the fibres; one distorted log volume is sampled on every cut. Pores and rays are dropped (they read
// as noise at cabin scale); the fine fibre and curl terms stay for tier full and up.
vec3 kgwWood(vec3 g, float endGrain, vec3 lightWood, vec3 lateWood, float seed, float px, out float relief) {
  g += vec3(0.71 * seed, 0.23 * seed, 0.09 * seed);
  vec2 branch = vec2((g.x - 0.95 - seed * 0.15) * 0.70, (g.y - 0.18) * 1.9);
  float knot = exp(-2.5 * dot(branch, branch));
  float sweep = 0.11 * sin(g.x * 0.87 + seed) + 0.049 * g.x + 0.084 * knot * sin(g.y * 4.1);
  g.z += 0.26 * knot + 0.049 * g.x + 0.035 * sin(g.x * 2.3 + g.y);
  vec2 section = vec2(g.y + sweep, g.z + 0.86 + 0.065 * sin(g.x * 0.85)) * vec2(1.0, 0.85);
  float radius = length(section);
  float variation = kgwGrainN(vec2(g.x * 0.48, radius * 2.6) + seed);
  float cycle = radius * 15.3 + 0.59 * sin(radius * 9.0) + 0.67 * variation;
#if KGW_TIER >= 2
  cycle += 0.17 * kgwNoise(vec2(radius * 32.0, g.x * 0.9));
#endif
  float growth = fract(cycle);
  float late = smoothstep(0.58, 0.91, growth) * (1.0 - smoothstep(0.91, 1.0, growth));
  float resolve = 1.0 - smoothstep(0.018, 0.065, px);
  float figure = kgwGrainN(vec2(g.x * 0.81, radius * 21.7));
  vec3 c = mix(lightWood, lateWood, 0.115 + 0.31 * figure + (0.12 + 0.10 * endGrain) * late * resolve);
  float fine = 0.0;
#if KGW_TIER >= 2
  fine = kgwGrainN(vec2(g.x * 4.2 + seed, radius * 121.0 + variation * 4.0)) * resolve;
  float curling = kgwNoise(vec2(g.x * 1.7, radius * 37.0)) + kgwNoise(vec2(g.x * 2.9, radius * 71.0));
  c *= 0.81 + 0.17 * variation + 0.10 * figure + 0.11 * fine + 0.045 * (curling - 1.0);
#else
  c *= 0.86 + 0.17 * variation + 0.10 * figure;
#endif
  c *= 1.0 - 0.13 * knot * smoothstep(0.40, 0.85, kgwNoise(vec2(g.x * 12.0, radius * 24.0)));
  c *= 1.0 - endGrain * (0.065 + 0.08 * late);
  relief = 0.055 * late * resolve + 0.08 * fine;
  return c;
}

// Boards along the grain axis g: seams across, staggered butt joints along, and (painted) weathered paint over
// silvered wood outside the walls.
void kgwBoards(vec3 p, vec3 n, int g, float px, float inside, bool painted, inout vec3 col, inout float h, inout float rough) {
  int d = kgwDom(n);
  float endG = d == g ? 1.0 : 0.0;
  int o = d != g ? 3 - g - d : (g == 0 ? 1 : 0);
  int t = 3 - g - o;
  float W = painted ? 0.18 : 0.2;
  float along = kgwComp(p, g), across = kgwComp(p, o);
  float bi = floor(across / W), fa = across / W - bi;
  float jo = kgwHash12(vec2(bi, 3.1));
  float seg = floor(along / 1.7 + jo);
  float seed = kgwHash12(vec2(bi, seg) + 0.5) * 9.0;
  float rel;
  vec3 base = col;
  vec3 wood = kgwWood(vec3(along, (fa - 0.5) * W, kgwComp(p, t)) * 4.0, endG, base * 1.2, base * vec3(0.5, 0.43, 0.38), seed, px * 4.0, rel);
  wood *= 0.9 + 0.2 * kgwHash12(vec2(seed, 1.7));
  float vis = (1.0 - endG) * (1.0 - smoothstep(0.008, 0.03, px));
  float eA = min(fa, 1.0 - fa) * W;
  float eL = (0.5 - abs(fract(along / 1.7 + jo) - 0.5)) * 1.7;
  float seam = vis * max(1.0 - smoothstep(0.0, 0.005 + px, eA), 1.0 - smoothstep(0.0, 0.004 + px, eL));
  if (painted) {
    float w = kgwFbm(vec2(along * 2.2, across * 9.0) + seed, KGW_OCT);
    float brush = kgwFbm(vec2(along * 3.0, across * 60.0), KGW_OCT) * (1.0 - smoothstep(0.004, 0.02, px));
    float out_ = 1.0 - inside;
    float expo = out_ * (0.25 + 0.35 * (1.0 - smoothstep(KGW_F + 0.2, KGW_F + 1.2, p.y))) + 0.2 * (1.0 - smoothstep(0.0, 0.03, eA)) * (1.0 - 0.7 * inside);
    float peel = smoothstep(0.66, 0.74, w + expo * 0.4);
    vec3 paint = base * (0.94 + 0.1 * brush);
    vec3 silver = mix(vec3(dot(wood, vec3(0.3, 0.55, 0.15))), wood, 0.35) * vec3(0.95, 0.96, 1.0);
    col = mix(paint, silver, peel);
    h = rel * 0.0012 * peel + (1.0 - peel) * (0.0005 + 0.0003 * brush) - seam * 0.004;
    rough = mix(0.68, 0.86, peel);
  } else {
    col = wood;
    h = rel * 0.0015 - seam * 0.004;
    rough = 0.6 + 0.15 * endG + 0.1 * rel;
  }
  col *= 1.0 - 0.45 * seam;
}

// Round logs along g: growth rings, sapwood and a checked crack on the end grain (cylinder cap uvs are centered at
// 0.5), draw-knife streaks, bark remnants and long checks on the side, continuous around the log (3D noise on the
// circumference, no atan seam).
void kgwLogs(vec3 p, vec3 n, vec2 uv, int g, float px, float inside, inout vec3 col, inout float h, inout float rough) {
  int d = kgwDom(n);
  vec3 base = col;
  if (d == g) {
    vec2 q = uv - 0.5;
    float r = length(q) * 2.0, a = atan(q.y, q.x);
    float seed = kgwHash12(floor(kgwProj(p, d) * 3.0));
    float wob = 0.3 * kgwNoise(vec2(a * 2.0 + seed * 7.0, r * 3.0));
    float ring = fract(r * 7.0 + wob);
    float lateR = smoothstep(0.55, 0.88, ring) * (1.0 - smoothstep(0.88, 1.0, ring)) * (1.0 - smoothstep(0.004, 0.012, px));
    vec3 c = mix(base * vec3(0.95, 0.78, 0.66), base * vec3(1.45, 1.32, 1.12), smoothstep(0.3, 0.75, r));
    c *= 1.0 - 0.3 * lateR;
    float ca = abs(fract(a * 0.15915 + seed) - 0.5) * 6.2832 * r * 0.1;
    float crack = (1.0 - smoothstep(0.0, 0.003 + px, ca)) * smoothstep(0.12, 0.35, r) * (1.0 - smoothstep(0.85, 0.9, r));
    c = mix(c, base * 0.5, smoothstep(0.86, 0.94, r));
    col = c * (1.0 - 0.6 * crack);
    h = -lateR * 0.0006 - crack * 0.004;
    rough = 0.88;
    return;
  }
  int o1 = g == 0 ? 1 : 0;
  int o2 = g == 2 ? 1 : 2;
  float along = kgwComp(p, g);
  vec3 cp = vec3(along, kgwComp(n, o1) * 0.14, kgwComp(n, o2) * 0.14);
  float fade = 1.0 - smoothstep(0.004, 0.02, px);
  float streak = 0.5 + 0.5 * kgwSnoise3(cp * vec3(1.6, 42.0, 42.0));
#if KGW_TIER >= 2
  streak = streak * 0.7 + 0.3 * (0.5 + 0.5 * kgwSnoise3(cp * vec3(5.0, 110.0, 110.0)));
#endif
  streak = mix(0.5, streak, fade);
  float facet = 0.5 + 0.5 * kgwSnoise3(cp * vec3(0.9, 11.0, 11.0) + 4.0);
  float bark = smoothstep(0.55, 0.75, 0.5 + 0.5 * kgwSnoise3(cp * vec3(0.7, 6.0, 6.0) + 9.0));
  float cn = kgwSnoise3(cp * vec3(0.5, 8.0, 8.0) + 17.0);
  float crack = (1.0 - smoothstep(0.0, 0.025 + px * 16.0, abs(cn))) * smoothstep(0.45, 0.7, kgwNoise(vec2(along * 0.8, 5.0))) * fade;
  vec3 c = base * (0.8 + 0.28 * streak + 0.12 * facet);
  c = mix(c, base * vec3(0.5, 0.46, 0.44), bark * 0.75);
  float silver = (1.0 - inside) * 0.3 * smoothstep(0.3, 0.8, facet);
  c = mix(c, vec3(dot(c, vec3(0.33))) * vec3(0.92, 0.95, 1.0), silver);
  c *= 0.78 + 0.22 * smoothstep(-0.9, 0.3, n.y);
  col = c * (1.0 - 0.55 * crack);
  h = 0.0014 * streak + 0.002 * facet + 0.0012 * bark - 0.004 * crack;
  rough = 0.82 + 0.08 * bark;
}

// Fieldstone and brick: Worley chisel pits with a per-cell tone, mottling, specks, lichen outside.
void kgwStone(vec3 p, vec3 n, float px, float inside, inout vec3 col, inout float h, inout float rough) {
  vec2 q = kgwProj(p, kgwDom(n));
  vec2 w = kgwWorley(q * 7.0);
  float mott = kgwFbm(q * 3.0, KGW_OCT);
  float fine = 1.0 - smoothstep(0.002, 0.01, px);
  float speck = kgwHash12(floor(q * 260.0)) - 0.5;
  vec3 c = col * (0.82 + 0.34 * mott) * (0.93 + 0.14 * w.y) * (1.0 + 0.14 * speck * fine);
  float lichen = (1.0 - inside) * smoothstep(0.62, 0.76, kgwFbm(q * 2.2 + 11.0, KGW_OCT)) * 0.45;
  col = mix(c, vec3(0.2, 0.24, 0.13), lichen);
  h = -w.x * w.x * 0.005 + mott * 0.003;
  rough = 0.88 + 0.08 * lichen;
}

// Corrugated galvanized tin, troughs running down the slope. The profile is glsl-studies
// 06_lapped_corrugated_sheet.glsl wave() and its zinc crystal spangle (Copyright (c) 2026 Gökay Aydoğan, MIT), scaled
// to a 76 mm pitch; rust streaks run up from the eaves.
void kgwTin(vec3 p, vec3 n, float px, inout vec3 col, inout float h, inout float rough, inout float metal) {
  float P = 0.076;
  float cv = 1.0 - smoothstep(P * 0.15, P * 0.4, px);
  float wv = cos(6.2832 * p.x / P);
  h = 0.008 * wv * cv;
  vec2 uv = vec2(p.x, p.z + p.y * 0.32);
  float sw = 1.0 - smoothstep(0.005, 0.02, px);
  float zinc = 0.52 * kgwWorley(uv * 60.0).y + 0.48 * kgwGrainN(uv * 8.0);
#if KGW_TIER >= 2
  zinc = 0.52 * kgwWorley(uv * 60.0).y + 0.27 * kgwWorley(uv * 120.0).y + 0.21 * kgwGrainN(uv * 8.0);
#endif
  float ox = kgwGrainN(uv * 3.7);
  float eave = p.z > KGW_HZ + 0.36 ? KGW_EAVE_PORCH : (p.x > KGW_HX + 0.36 ? KGW_EAVE_WING : KGW_EAVE_MAIN);
  float rust = (1.0 - smoothstep(0.0, 0.9, max(p.y - eave, 0.0)))
    * smoothstep(0.42, 0.72, kgwFbm(vec2(p.x * 16.0, p.y * 1.4 + abs(p.z) * 0.8), KGW_OCT))
    * (0.6 + 0.4 * (0.5 - 0.5 * wv));
  vec3 c = col * (0.86 + 0.18 * mix(0.5, zinc, sw)) * (0.9 + 0.15 * ox);
  col = mix(c, vec3(0.30, 0.12, 0.045), rust * 0.85);
  // weathered, not polished: a broad soft sheen under the moon, never a hot bloom spot
  rough = mix(0.5 + 0.15 * ox, 0.88, rust);
  metal = mix(0.6, 0.2, rust);
  h += rust * 0.0006 * kgwNoise(uv * 90.0) * sw;
}

// Split cedar shakes: grain grooves down the slope, silvered, moss outside; the reduced tier draws whole courses,
// so it cuts staggered keyways into them.
void kgwShake(vec3 p, float px, float inside, inout vec3 col, inout float h, inout float rough) {
  float sd = abs(p.z);
  float fine = 1.0 - smoothstep(0.003, 0.015, px);
  float grain = kgwFbm(vec2(p.x * 45.0, sd * 2.5), KGW_OCT);
  float groove = smoothstep(0.55, 0.9, kgwNoise(vec2(p.x * 140.0, sd * 1.5))) * fine;
  float tone = 1.0, gap = 0.0;
#if KGW_TIER <= 1
  float course = floor(sd / 0.22);
  float xo = p.x + kgwHash12(vec2(course, 4.0)) * 0.3;
  float ci = floor(xo / 0.24), fx = fract(xo / 0.24);
  gap = 1.0 - smoothstep(0.0, 0.01 + px, min(fx, 1.0 - fx) * 0.24);
  tone = 0.85 + 0.3 * kgwHash12(vec2(ci, course));
#endif
  vec3 c = col * tone * (0.85 + 0.3 * grain) * (1.0 - 0.18 * groove);
  float moss = (1.0 - inside) * smoothstep(0.6, 0.78, kgwFbm(vec2(p.x, sd) * 1.6 + 5.0, KGW_OCT)) * 0.45;
  c = mix(c, vec3(dot(c, vec3(0.33))) * vec3(0.93, 0.96, 1.0), 0.22);
  c = mix(c, vec3(0.06, 0.09, 0.035), moss);
  col = c * (1.0 - 0.6 * gap);
  h = grain * 0.0016 * fine - groove * 0.0012 - gap * 0.004;
  rough = 0.9;
}

void kgwFabric(vec3 p, vec3 n, float px, inout vec3 col, inout float h, inout float rough) {
  vec2 q = kgwProj(p, kgwDom(n));
  float fv = 1.0 - smoothstep(0.0015, 0.006, px);
  float weave = sin(q.x * 900.0) * sin(q.y * 900.0) * 0.5 + 0.5;
  float mott = kgwFbm(q * 9.0, KGW_OCT);
  col *= (0.9 + 0.18 * mott) * (1.0 - 0.12 * weave * fv);
  h = weave * 0.0004 * fv + mott * 0.0012;
  rough = 0.96;
}

// Cast iron (dark: hammered, rusty outside) or brass (bright and warm: tarnished).
void kgwMetal(vec3 p, vec3 n, float px, float inside, inout vec3 col, inout float h, inout float rough, inout float metal) {
  vec2 q = kgwProj(p, kgwDom(n));
  float b = smoothstep(0.12, 0.3, max(col.r, max(col.g, col.b)));
  float fine = 1.0 - smoothstep(0.002, 0.01, px);
  float ham = kgwFbm(q * 30.0, KGW_OCT);
  float pat = kgwFbm(q * 7.0 + 2.0, KGW_OCT);
  float rust = (1.0 - b) * smoothstep(0.58, 0.75, pat) * (0.25 + 0.75 * (1.0 - inside));
  col *= mix(0.85 + 0.3 * ham, 0.9 + 0.15 * ham, b) * (1.0 - 0.25 * b * smoothstep(0.4, 0.8, pat));
  col = mix(col, vec3(0.16, 0.06, 0.025), rust * 0.7);
  rough = mix(mix(0.5 + 0.2 * pat, 0.3 + 0.12 * pat, b), 0.85, rust);
  metal = mix(mix(0.75, 0.95, b), 0.25, rust);
  h = ham * 0.0008 * fine;
}

// Painted standing-seam metal: flat pans 0.45 wide across x between raised seams (the seams are geometry, on the
// same lines), a tone per pan, a soft oil-canning ripple, faint streaks down the slope and a chalky salt bloom
// rising from the eaves instead of rust.
void kgwSeam(vec3 p, float px, inout vec3 col, inout float h, inout float rough, inout float metal) {
  float pan = floor(p.x / 0.45), fx = fract(p.x / 0.45);
  float down = abs(p.z);
  float fine = 1.0 - smoothstep(0.004, 0.02, px);
  float can = sin(fx * 3.1416) * (kgwNoise(vec2(pan * 3.7, down * 1.3)) - 0.5);
  float streak = kgwFbm(vec2(p.x * 26.0, down * 0.7), KGW_OCT);
  float eave = p.z > KGW_HZ + 0.36 ? KGW_EAVE_PORCH : (p.x > KGW_HX + 0.36 ? KGW_EAVE_WING : KGW_EAVE_MAIN);
  float salt = (1.0 - smoothstep(0.0, 1.3, max(p.y - eave, 0.0)))
    * smoothstep(0.42, 0.74, kgwFbm(vec2(p.x * 7.0, p.y * 2.4 + down), KGW_OCT));
  vec3 c = col * (0.93 + 0.1 * kgwHash12(vec2(pan, 7.3))) * (0.93 + 0.12 * mix(0.5, streak, fine));
  col = mix(c, vec3(0.86, 0.88, 0.86), salt * 0.45);
  h = 0.004 * can + 0.0004 * streak * fine;
  rough = mix(0.4 + 0.12 * streak, 0.8, salt);
  metal = mix(0.35, 0.08, salt);
}

void kgwPlain(vec3 p, vec3 n, inout vec3 col, inout float h) {
  float m = kgwFbm(kgwProj(p, kgwDom(n)) * 4.0, KGW_OCT);
  col *= 0.93 + 0.13 * m;
  h = m * 0.0008;
}
#endif

void kgwSurface(int kind, int axis, vec3 p, vec3 n, vec2 uv, float px, float inside, inout vec3 col, inout float h, inout float rough, inout float metal) {
  kgwKindRM(kind, col, rough, metal);
#if KGW_TIER == 0
  int d = kgwDom(n);
  float gN;
  if (kind == 1 || kind == 2 || kind == 8) {
    int o = d != axis ? 3 - axis - d : (axis == 0 ? 1 : 0);
    gN = kgwNoise(vec2(kgwComp(p, axis) * 2.0, kgwComp(p, o) * 40.0));
  } else gN = kgwNoise(kgwProj(p, d) * 6.0);
  col *= 0.92 + 0.16 * gN;
#else
  if (kind == 1 || kind == 8) kgwBoards(p, n, axis, px, inside, kind == 8, col, h, rough);
  else if (kind == 2) kgwLogs(p, n, uv, axis, px, inside, col, h, rough);
  else if (kind == 3) kgwStone(p, n, px, inside, col, h, rough);
  else if (kind == 4) kgwTin(p, n, px, col, h, rough, metal);
  else if (kind == 5) kgwShake(p, px, inside, col, h, rough);
  else if (kind == 6) kgwFabric(p, n, px, col, h, rough);
  else if (kind == 7) kgwMetal(p, n, px, inside, col, h, rough, metal);
  else if (kind == 9) kgwSeam(p, px, col, h, rough, metal);
  else kgwPlain(p, n, col, h);
#endif
}
`;

const SURF_FRAG_COLOR = /* glsl */ `
#include <color_fragment>
float kgwH = 0.0, kgwRough = roughness, kgwMetal = metalness;
vec3 kgwA = abs(vKgwCab);
float kgwInside = (1.0 - smoothstep(KGW_IX - 0.05, KGW_IX + 0.12, kgwA.x))
  * (1.0 - smoothstep(KGW_IZ - 0.05, KGW_IZ + 0.12, kgwA.z))
  * smoothstep(KGW_F - 0.15, KGW_F - 0.02, vKgwCab.y)
  * (vKgwCab.y > KGW_WT ? step(normalize(vKgwCabN).y, 0.0) : 1.0);
// the workshop wing, from the main room's right wall out to its own
float kgwWing = smoothstep(KGW_HX - 0.12, KGW_HX + 0.05, vKgwCab.x)
  * (1.0 - smoothstep(KGW_WX1 - 0.05, KGW_WX1 + 0.12, vKgwCab.x))
  * (1.0 - smoothstep(KGW_IZ - 0.05, KGW_IZ + 0.12, kgwA.z))
  * smoothstep(KGW_F - 0.15, KGW_F - 0.02, vKgwCab.y)
  * (vKgwCab.y > KGW_WTW ? step(normalize(vKgwCabN).y, 0.0) : 1.0);
kgwInside = max(kgwInside, kgwWing);
#if KGW_DETAIL
{
  int kgwKind = int(floor(vKgwSurf + 0.01));
  int kgwAxis = int(floor(fract(vKgwSurf + 0.01) * 4.0));
  vec3 kgwCol = diffuseColor.rgb;
  kgwSurface(kgwKind, kgwAxis, vKgwObj, normalize(vKgwObjN), vKgwUv, length(fwidth(vKgwObj)), kgwInside, kgwCol, kgwH, kgwRough, kgwMetal);
  diffuseColor.rgb = kgwCol;
}
#endif
`;

const SURF_FRAG_BUMP = /* glsl */ `
#include <normal_fragment_maps>
#if KGW_DETAIL && KGW_TIER > 0
normal = kgwBump(-vViewPosition, normal, kgwH, 1.0);
#endif
`;

// The interior bounce: a warm fill that faces the hearth and falls off from it, only inside the walls; and a soft
// knee on the direct light inside, so the faces right next to the fire and the lamp do not blow out to white.
const SURF_FRAG_LIGHT = /* glsl */ `
#include <lights_fragment_end>
{
  vec3 kgwToF = uKgwFire - vKgwCab;
  float kgwD2 = max(dot(kgwToF, kgwToF), 1e-4);
  float kgwFace = 0.4 + 0.6 * max(dot(normalize(vKgwCabN), kgwToF * inversesqrt(kgwD2)), 0.0);
  vec3 kgwBounce = vec3(1.0, 0.58, 0.3) * (0.05 + 0.22 / (1.0 + 0.12 * kgwD2)) * kgwFace * uKgwWarm * kgwInside;
  // the wing's wall lantern has no light of its own (the tier's light budget stays the main room's): a fill instead
  vec3 kgwToL = KGW_WLAMP - vKgwCab;
  float kgwL2 = max(dot(kgwToL, kgwToL), 1e-4);
  float kgwLF = 0.4 + 0.6 * max(dot(normalize(vKgwCabN), kgwToL * inversesqrt(kgwL2)), 0.0);
  kgwBounce += vec3(1.0, 0.68, 0.38) * (0.04 + 0.24 / (1.0 + 0.3 * kgwL2)) * kgwLF * uKgwWarm * kgwWing;
  reflectedLight.indirectDiffuse += kgwBounce * material.diffuseColor;
  float kgwKnee = mix(8.0, 0.7, kgwInside);
  float kgwM = max(reflectedLight.directDiffuse.r, max(reflectedLight.directDiffuse.g, reflectedLight.directDiffuse.b));
  if (kgwM > kgwKnee) { float e = kgwM - kgwKnee; reflectedLight.directDiffuse *= (kgwKnee + e / (1.0 + e)) / kgwM; }
  float kgwS = max(reflectedLight.directSpecular.r, max(reflectedLight.directSpecular.g, reflectedLight.directSpecular.b));
  float kgwKs = kgwKnee + 0.5;
  if (kgwS > kgwKs) { float e = kgwS - kgwKs; reflectedLight.directSpecular *= (kgwKs + e / (1.0 + e)) / kgwS; }
}
`;

// Lit from inside (threejs-sims-house-builder night-glow.ts roomLightTexture(), Copyright (c) 2026 Bassem Chagra,
// MIT): brighter toward the ceiling, curtains drawn in at the sides; procedural on the pane's uvs instead of a canvas.
const WINDOW_GLSL = /* glsl */ `
#include <color_fragment>
{
  float kgwRoom = mix(0.62, 1.0, smoothstep(0.0, 1.0, vKgwWin.y));
  float kgwE = min(vKgwWin.x, 1.0 - vKgwWin.x);
  float kgwCur = kgwE < 0.16 ? mix(0.5, 0.12, kgwE / 0.16) : mix(0.12, 0.0, clamp((kgwE - 0.16) / 0.14, 0.0, 1.0));
  vec2 kgwD = vKgwWin - vec2(0.5, 0.62);
  diffuseColor.rgb *= kgwRoom * (1.0 - kgwCur) * (1.0 + 0.12 * exp(-dot(kgwD, kgwD) * 8.0));
}
`;

// Flames (gremlin-church src/fx/Flames.js FLAME_VERT/FLAME_FRAG, Copyright (c) 2026 Token Gremlin, MIT): per-flame
// height flicker and a sway that grows up the flame, a warm core to an orange tip, a blue base. aFlame is
// (height 0..1, phase, base y, flame height).
const FLAME_VERT = /* glsl */ `
#include <begin_vertex>
{
  float kgwPh = aFlame.y;
  float kgwFl = 1.0 + 0.14 * sin(uKgwTime * 11.0 + kgwPh) + 0.08 * sin(uKgwTime * 23.0 + kgwPh * 1.7);
  transformed.y = aFlame.z + (transformed.y - aFlame.z) * kgwFl;
  float kgwSw = 0.067 * aFlame.w * aFlame.x * aFlame.x;
  transformed.x += sin(uKgwTime * 3.1 + kgwPh) * kgwSw;
  transformed.z += cos(uKgwTime * 2.7 + kgwPh) * kgwSw;
  vKgwFH = aFlame.x;
  vKgwFG = kgwFl;
}
`;

const FLAME_FRAG = /* glsl */ `
#include <color_fragment>
{
  vec3 kgwC = mix(vec3(1.0, 0.92, 0.7), vec3(1.0, 0.45, 0.08), smoothstep(0.2, 1.0, vKgwFH));
  kgwC = mix(kgwC, vec3(0.3, 0.4, 1.0), smoothstep(0.18, 0.0, vKgwFH) * 0.5);
  diffuseColor.rgb = kgwC * uKgwFlameI * vKgwFG * (1.0 - 0.55 * smoothstep(0.6, 1.0, vKgwFH));
}
`;

// The soft additive halo (Flames.js HALO_VERT/HALO_FRAG): a camera-facing quad per light, breathing with the flame.
const HALO_VERT = /* glsl */ `
attribute vec3 aCenter;
uniform float uKgwTime;
varying vec2 vKgwUv;
varying float vKgwF;
void main() {
  vKgwUv = uv;
  float ph = fract(sin(dot(aCenter.xz, vec2(12.9898, 78.233))) * 43758.5453) * 6.2831;
  vKgwF = 0.85 + 0.15 * sin(uKgwTime * 9.0 + ph);
  vec4 mv = modelViewMatrix * vec4(aCenter, 1.0);
  mv.xy += position.xy * (0.9 + 0.1 * vKgwF);
  gl_Position = projectionMatrix * mv;
}
`;

const HALO_FRAG = /* glsl */ `
uniform float uKgwHaloI;
uniform vec3 uKgwHaloC;
varying vec2 vKgwUv;
varying float vKgwF;
void main() {
  float d = length(vKgwUv - 0.5) * 2.0;
  float g = exp(-d * d * 5.0) * (1.0 - smoothstep(0.7, 1.0, d));
  gl_FragColor = vec4(uKgwHaloC * g * uKgwHaloI * vKgwF, 1.0);
}
`;

type Put = (g: THREE.BufferGeometry, c: THREE.ColorRepresentation, k?: number) => void;
interface Hole { u0: number; u1: number; y0: number; y1: number }
interface Wall { m: THREE.Matrix4; parent: THREE.Object3D; yaw: number; side: boolean; front: boolean; holes: Hole[]; put: Put; glow: Put }
interface Bucket { parent: THREE.Object3D; mat: THREE.Material; ink: number; geos: THREE.BufferGeometry[] }

// Build-time scratch (never touched by update()).
const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _e = new THREE.Euler();
const _p = new THREE.Vector3();
const _s = new THREE.Vector3(1, 1, 1);
const _c = new THREE.Color();

function at<G extends THREE.BufferGeometry>(g: G, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): G {
  _e.set(rx, ry, rz);
  _q.setFromEuler(_e);
  _p.set(x, y, z);
  _m.compose(_p, _q, _s);
  g.applyMatrix4(_m);
  return g;
}

function xform(x: number, y: number, z: number, yaw = 0): THREE.Matrix4 {
  return new THREE.Matrix4().compose(new THREE.Vector3(x, y, z), new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 1, 0), yaw), new THREE.Vector3(1, 1, 1));
}

function paint(g: THREE.BufferGeometry, c: THREE.ColorRepresentation): THREE.BufferGeometry {
  _c.set(c);
  const n = g.getAttribute("position").count;
  const a = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) { a[i * 3] = _c.r; a[i * 3 + 1] = _c.g; a[i * 3 + 2] = _c.b; }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

function shade(hex: number, rnd: () => number, amt: number): THREE.Color {
  return new THREE.Color(hex).offsetHSL(0, 0, (rnd() - 0.5) * amt);
}

function hdr(r: number, g: number, b: number): THREE.Color {
  return new THREE.Color().setRGB(r, g, b);
}

/** An AABB around a w x d footprint centered at x/z and turned by yaw. */
function footprint(x: number, z: number, yaw: number, hx: number, hz: number): KgwBox {
  const c = Math.abs(Math.cos(yaw)), s = Math.abs(Math.sin(yaw));
  const ex = c * hx + s * hz, ez = s * hx + c * hz;
  return { minX: x - ex, maxX: x + ex, minZ: z - ez, maxZ: z + ez };
}

const _d = new THREE.Vector3();
const _up = new THREE.Vector3(0, 1, 0);

/** An open thin cylinder from a to b (ropes, wires). */
function rod(ax: number, ay: number, az: number, bx: number, by: number, bz: number, r: number, seg: number): THREE.BufferGeometry {
  _d.set(bx - ax, by - ay, bz - az);
  const len = Math.max(_d.length(), 1e-5);
  const g = new THREE.CylinderGeometry(r, r, len, seg, 1, true);
  _q.setFromUnitVectors(_up, _d.multiplyScalar(1 / len));
  _p.set((ax + bx) / 2, (ay + by) / 2, (az + bz) / 2);
  _m.compose(_p, _q, _s);
  g.applyMatrix4(_m);
  return g;
}

function plankTexture(kit: WorldKit, seed: number, hue: number, sat: number, light: number): THREE.CanvasTexture {
  return kit.canvasTexture(1024, 768, (ctx) => {
    const r = kit.random(seed);
    const rows = 24, rh = 768 / rows; // ~0.21 wide boards across the 5.0 deep room
    for (let i = 0; i < rows; i++) {
      let x = -r() * 240;
      while (x < 1024) {
        const len = 150 + r() * 280;
        const l = light + (r() - 0.5) * 10, h = hue + (r() - 0.5) * 8;
        ctx.fillStyle = `hsl(${h.toFixed(1)}, ${sat}%, ${l.toFixed(1)}%)`;
        ctx.fillRect(x, i * rh, len, rh);
        ctx.strokeStyle = `hsla(${h.toFixed(1)}, ${sat}%, ${(l - 14).toFixed(1)}%, 0.35)`;
        ctx.lineWidth = 1;
        for (let k = 0; k < 3; k++) {
          const y = i * rh + 4 + r() * (rh - 8);
          ctx.beginPath();
          ctx.moveTo(x, y);
          ctx.bezierCurveTo(x + len * 0.3, y + (r() - 0.5) * 6, x + len * 0.7, y + (r() - 0.5) * 6, x + len, y);
          ctx.stroke();
        }
        ctx.fillStyle = "rgba(40,22,10,0.55)";
        ctx.fillRect(x, i * rh, 2, rh);
        ctx.fillStyle = "rgba(25,15,8,0.7)";
        ctx.fillRect(x + 8, i * rh + rh * 0.25, 3, 3);
        ctx.fillRect(x + 8, i * rh + rh * 0.7, 3, 3);
        x += len;
      }
      ctx.fillStyle = "rgba(35,20,10,0.6)";
      ctx.fillRect(0, i * rh, 1024, 2);
    }
  });
}

function quiltTexture(kit: WorldKit, seed: number, pal: readonly string[]): THREE.CanvasTexture {
  return kit.canvasTexture(256, 256, (ctx) => {
    const r = kit.random(seed);
    const n = 6, s = 256 / n;
    const pick = (): string => pal[Math.floor(r() * pal.length)] ?? "#c8553f";
    for (let i = 0; i < n; i++) {
      for (let j = 0; j < n; j++) {
        const x = i * s, y = j * s;
        ctx.fillStyle = pick();
        ctx.fillRect(x, y, s, s);
        const kind = r();
        ctx.fillStyle = pick();
        if (kind < 0.4) { // half-square triangle
          ctx.beginPath();
          ctx.moveTo(x, y);
          ctx.lineTo(x + s, y);
          ctx.lineTo(x, y + s);
          ctx.closePath();
          ctx.fill();
        } else if (kind < 0.65) { // nine-patch center
          ctx.fillRect(x + s / 3, y + s / 3, s / 3, s / 3);
        } else { // calico dots
          ctx.globalAlpha = 0.5;
          for (let k = 0; k < 9; k++) ctx.fillRect(x + 3 + r() * (s - 6), y + 3 + r() * (s - 6), 2, 2);
          ctx.globalAlpha = 1;
        }
      }
    }
    ctx.strokeStyle = "rgba(250,244,230,0.85)";
    ctx.lineWidth = 1.2;
    ctx.setLineDash([3, 3]);
    for (let i = 0; i <= n; i++) {
      ctx.beginPath(); ctx.moveTo(i * s + 1, 0); ctx.lineTo(i * s + 1, 256); ctx.stroke();
      ctx.beginPath(); ctx.moveTo(0, i * s + 1); ctx.lineTo(256, i * s + 1); ctx.stroke();
    }
  });
}

/** A braided rag rug: concentric rings with chevron ticks, drawn on a circle (the mesh scales it to an oval). */
function rugTexture(kit: WorldKit, pal: readonly string[]): THREE.CanvasTexture {
  return kit.canvasTexture(512, 512, (ctx) => {
    const ring = 22;
    for (let k = 0, rad = 256; rad > 6; k++, rad -= ring) {
      ctx.fillStyle = pal[k % pal.length] ?? "#8c3b30";
      ctx.beginPath();
      ctx.arc(256, 256, rad, 0, Math.PI * 2);
      ctx.fill();
      const mid = rad - ring / 2;
      if (mid < 6) continue;
      const steps = Math.max(10, Math.floor((2 * Math.PI * mid) / 9));
      ctx.strokeStyle = "rgba(0,0,0,0.22)";
      ctx.lineWidth = 2;
      for (let s = 0; s < steps; s++) {
        const a = (s / steps) * Math.PI * 2, d = (s % 2 ? 1 : -1) * (6 / mid);
        ctx.beginPath();
        ctx.moveTo(256 + Math.cos(a) * (mid - ring * 0.38), 256 + Math.sin(a) * (mid - ring * 0.38));
        ctx.lineTo(256 + Math.cos(a + d) * (mid + ring * 0.38), 256 + Math.sin(a + d) * (mid + ring * 0.38));
        ctx.stroke();
      }
      ctx.strokeStyle = "rgba(30,15,10,0.35)";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(256, 256, rad - 0.5, 0, Math.PI * 2);
      ctx.stroke();
    }
  });
}

function starShape(ro: number, ri: number, n: number): THREE.Shape {
  const s = new THREE.Shape();
  for (let i = 0; i < n * 2; i++) {
    const r = i % 2 ? ri : ro, a = Math.PI / 2 + (i * Math.PI) / n;
    if (i === 0) s.moveTo(Math.cos(a) * r, Math.sin(a) * r);
    else s.lineTo(Math.cos(a) * r, Math.sin(a) * r);
  }
  s.closePath();
  return s;
}

/** P-WORLDS.KG10 (ADR-0715): the rod rack's mount. `group` is rack-local (rackSlot() coordinates, y 0 at the floor);
 *  `headroom(lz)` is the rack-local height a rod tip may reach under the wing roof at rack-local z `lz` (the rods lean
 *  back toward -z, into the room, where the roof rises); `mesh()` wraps a vertex-colored geometry (position, normal,
 *  color) in the cabin's material, picking as the "rack" station. The caller owns the geometry. */
export interface KgwCabinRack {
  readonly group: THREE.Group;
  headroom(lz: number): number;
  mesh(g: THREE.BufferGeometry): THREE.Mesh;
}

/** The cabin as buildCabin makes it: the shared KgwCabin plus the rod rack's mount (KG10). */
export type KgwCabinBuilt = KgwCabin & { readonly rack: KgwCabinRack };

export function buildCabin(kit: WorldKit, o: KgwCabinOptions): KgwCabinBuilt {
  const florida = o.style === "florida";
  const island = o.style === "island";
  const framed = florida || island; // sawn-lumber shells with painted trim (the Ozarks cabin is logs)
  const P = florida ? FLORIDA : island ? ISLAND : OZARKS;
  const tier = o.tier;
  const minimal = tier === "minimal";
  const lo = minimal || tier === "reduced";
  const hi = tier === "ultra" || tier === "cinematic";
  const SEG = lo ? 6 : hi ? 14 : 10;
  const RSEG = lo ? 1 : 2;
  const NIN = framed ? 0 : -0.04; // wall-local depth of the inner and outer skins (logs bulge past the plan)
  const NOUT = framed ? 0.225 : 0.27;
  const rnd = kit.random(florida ? 0x0f10a1 : island ? 0x15a4d0 : 0x02a4c5);

  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const texs: THREE.Texture[] = [];
  const buckets: Bucket[] = [];

  const basic = (p: THREE.MeshBasicMaterialParameters): THREE.MeshBasicMaterial => { const m = new THREE.MeshBasicMaterial({ toneMapped: false, ...p }); mats.push(m); return m; };

  // ── surface materials ──────────────────────────────────────────────────────
  const tierN = minimal ? 0 : lo ? 1 : 2;
  // Shared uniform objects: the programs pick these very objects up, so update() works before the first compile.
  const U = {
    uKgwWarm: { value: 1 },
    uKgwFire: { value: new THREE.Vector3() },
    uKgwCabinInv: { value: new THREE.Matrix4() },
  };
  /** A MeshStandardMaterial with the cabin's surface chunks; `detail` false keeps only the interior warmth (mapped parts). */
  const std = (p: THREE.MeshStandardMaterialParameters, detail: boolean): THREE.MeshStandardMaterial => {
    const m = new THREE.MeshStandardMaterial(p);
    const key = `kgw-cabin-${detail ? "surf" : "warm"}-${tierN}`;
    m.onBeforeCompile = (shader) => {
      Object.assign(shader.uniforms, U);
      shader.vertexShader = shader.vertexShader
        .replace("#include <common>", `#include <common>\n${SURF_VERT_PARS}`)
        .replace("#include <begin_vertex>", SURF_VERT_MAIN);
      shader.fragmentShader = shader.fragmentShader
        .replace("#include <common>", `#include <common>\n${surfDefines(tierN, detail)}\n${SURF_FRAG_PARS}`)
        .replace("#include <color_fragment>", SURF_FRAG_COLOR)
        .replace("#include <roughnessmap_fragment>", "#include <roughnessmap_fragment>\nroughnessFactor = kgwRough;")
        .replace("#include <metalnessmap_fragment>", "#include <metalnessmap_fragment>\nmetalnessFactor = kgwMetal;")
        .replace("#include <normal_fragment_maps>", SURF_FRAG_BUMP)
        .replace("#include <lights_fragment_end>", SURF_FRAG_LIGHT);
    };
    m.customProgramCacheKey = () => key;
    mats.push(m);
    return m;
  };

  const vcMat = std({ vertexColors: true, roughness: 0.8, metalness: 0 }, true);
  const WINDOW_NIGHT = hdr(1.4, 0.92, 0.46), WINDOW_DAY = hdr(0.2, 0.15, 0.1); // KG17: lamplight, or a dim room by day
  const windowMat = basic({ color: WINDOW_NIGHT.clone() });
  windowMat.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec2 vKgwWin;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwWin = uv;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", "#include <common>\nvarying vec2 vKgwWin;")
      .replace("#include <color_fragment>", WINDOW_GLSL);
  };
  windowMat.customProgramCacheKey = () => "kgw-cabin-window";
  const flameU = { uKgwTime: { value: 0 }, uKgwFlameI: { value: 1.5 } };
  const flameMat = basic({ color: 0xffffff, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending });
  flameMat.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, flameU);
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nattribute vec4 aFlame;\nuniform float uKgwTime;\nvarying float vKgwFH;\nvarying float vKgwFG;")
      .replace("#include <begin_vertex>", FLAME_VERT);
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", "#include <common>\nuniform float uKgwFlameI;\nvarying float vKgwFH;\nvarying float vKgwFG;")
      .replace("#include <color_fragment>", FLAME_FRAG);
  };
  flameMat.customProgramCacheKey = () => "kgw-cabin-flame";
  const haloI = { value: 0.35 };
  const haloMat = new THREE.ShaderMaterial({
    uniforms: { uKgwTime: flameU.uKgwTime, uKgwHaloI: haloI, uKgwHaloC: { value: new THREE.Color(1.0, 0.62, 0.25) } },
    vertexShader: HALO_VERT,
    fragmentShader: HALO_FRAG,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  mats.push(haloMat);
  const halos: { x: number; y: number; z: number; s: number }[] = [];
  /** A flame cone standing on y0, tagged for the flicker (aFlame: height 0..1, phase, base y, flame height). */
  const flameCone = (r: number, h: number, x: number, y0: number, z: number, seg: number, k: number): THREE.BufferGeometry => {
    const g = new THREE.ConeGeometry(r, h, seg);
    g.translate(x, y0 + h / 2, z);
    const pos = g.getAttribute("position");
    const a = new Float32Array(pos.count * 4);
    const s = Math.sin(x * 12.9898 + z * 78.233 + k * 3.7) * 43758.5453;
    const ph = (s - Math.floor(s)) * Math.PI * 2;
    for (let i = 0; i < pos.count; i++) {
      a[i * 4] = Math.min(1, Math.max(0, (pos.getY(i) - y0) / h));
      a[i * 4 + 1] = ph;
      a[i * 4 + 2] = y0;
      a[i * 4 + 3] = h;
    }
    g.setAttribute("aFlame", new THREE.BufferAttribute(a, 4));
    return g;
  };

  // Palette key -> surface kind (exact hex first, else the nearest palette color, for the shaded parts).
  const kindHex = new Map<number, number>([...COMMON_KINDS, ...styleKinds(o.style, P)]);
  const kindNear = [...kindHex].map(([hex, k]) => ({ c: new THREE.Color(hex), k }));
  // Florida's walls, battens and lining are vertical boards whatever the slab's shape; the island's clapboard, laps
  // and shiplap run level, along the slab's longer horizontal side.
  const vertical = new Set<number>(florida ? [P.wall, P.batten, P.lining] : []);
  const level = new Set<number>(island ? [P.wall, P.batten, P.lining] : []);
  const kindOf = (c: THREE.ColorRepresentation): number => {
    if (typeof c === "number") {
      const k = kindHex.get(c);
      if (k !== undefined) return k;
    }
    _c.set(c);
    let best = K_PLAIN, bd = 0.012;
    for (const e of kindNear) {
      const d = (e.c.r - _c.r) ** 2 + (e.c.g - _c.g) ** 2 + (e.c.b - _c.b) ** 2;
      if (d < bd) { bd = d; best = e.k; }
    }
    return best;
  };
  const bulbMat = basic({ color: hdr(1.7, 1.2, 0.62) });
  const fireMat = basic({ color: 0xffffff, vertexColors: true });
  const glassMat = basic({ color: 0xfff2d6, transparent: true, opacity: 0.28, depthWrite: false });
  const screenMat = basic({ color: 0x1c2428, transparent: true, opacity: 0.42, depthWrite: false, side: THREE.DoubleSide });
  const GLOW_DARK = new THREE.Color(0x1a1008);
  const GLOW_HOT = hdr(2.2, 1.5, 0.55);
  const chestGlowMat = basic({ color: GLOW_DARK });
  const surfMat = new THREE.MeshBasicMaterial({ visible: false });
  mats.push(surfMat);

  let floorMat: THREE.MeshStandardMaterial | null = null;
  let quiltMat: THREE.MeshStandardMaterial;
  if (minimal) {
    quiltMat = std({ color: florida ? 0xc0604a : island ? 0x5fb3b6 : 0xa63a2e, roughness: 0.95 }, false);
  } else {
    const pt = plankTexture(kit, florida ? 11 : island ? 13 : 12, P.plank[0], P.plank[1], P.plank[2]);
    const qt = quiltTexture(kit, florida ? 21 : island ? 23 : 22, P.quilt);
    texs.push(pt, qt);
    floorMat = std({ map: pt, roughness: 0.62 }, false);
    quiltMat = std({ map: qt, roughness: 0.95 }, false);
  }
  const rt = rugTexture(kit, P.rug);
  texs.push(rt);
  const rugMat = std({ map: rt, roughness: 0.97 }, false);

  const FLAME_OUT = hdr(2.2, 0.75, 0.18);
  const EMBER = hdr(1.1, 0.3, 0.06);

  // ── groups ─────────────────────────────────────────────────────────────────
  const group = new THREE.Group();
  group.name = "kgw-cabin";
  const front = new THREE.Group();
  front.name = "kgw-cabin-front-wall";
  const roof = new THREE.Group();
  roof.name = "kgw-cabin-roof";
  const porchRoof = new THREE.Group();
  porchRoof.name = "kgw-cabin-porch-roof";
  group.add(front, roof, porchRoof);

  // ── batching ───────────────────────────────────────────────────────────────
  function bucket(parent: THREE.Object3D, mat: THREE.Material, ink: number): Bucket {
    let b = buckets.find((k) => k.parent === parent && k.mat === mat);
    if (!b) { b = { parent, mat, ink, geos: [] }; buckets.push(b); }
    return b;
  }
  /** Every part is painted (white when its material ignores vertex colors) and given its `aSurf` (the kind `k`, else
   *  inferred from the palette color, plus a quarter per grain axis: the part's longest extent) so each bucket merges
   *  cleanly. */
  function putter(parent: THREE.Object3D, mat: THREE.Material, ink: number, xf?: THREE.Matrix4): Put {
    const b = bucket(parent, mat, ink);
    return (g, c, k) => {
      if (xf) g.applyMatrix4(xf);
      const kind = k ?? kindOf(c);
      let axis = 1;
      const tone = k === undefined && typeof c === "number" ? c : -1;
      if (!vertical.has(tone)) {
        g.computeBoundingBox();
        const bb = g.boundingBox;
        if (bb) {
          const ex = bb.max.x - bb.min.x, ey = bb.max.y - bb.min.y, ez = bb.max.z - bb.min.z;
          axis = level.has(tone) ? (ex >= ez ? 0 : 2) : ex >= ey && ex >= ez ? 0 : ey >= ez ? 1 : 2;
        }
      }
      g.setAttribute("aSurf", new THREE.BufferAttribute(new Float32Array(g.getAttribute("position").count).fill(kind + axis * 0.25), 1));
      b.geos.push(paint(g, c));
    };
  }
  function flush(): void {
    for (const b of buckets) {
      if (!b.geos.length) continue;
      const g = kit.merge(b.geos);
      for (const s of b.geos) s.dispose();
      b.geos.length = 0;
      if (!g) continue;
      geos.push(g);
      const mesh = new THREE.Mesh(g, b.mat);
      mesh.matrixAutoUpdate = false; // positions are baked into the merged geometry
      b.parent.add(mesh);
      if (b.ink > 0) kit.outline(mesh, b.ink);
    }
  }

  const box = (w: number, h: number, d: number, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): THREE.BufferGeometry =>
    at(new THREE.BoxGeometry(w, h, d), x, y, z, rx, ry, rz);
  const rbox = (w: number, h: number, d: number, r: number, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): THREE.BufferGeometry =>
    at(kit.roundedBox(w, h, d, RSEG, Math.max(0.001, Math.min(r, Math.min(w, h, d) / 2 - 0.002))), x, y, z, rx, ry, rz);
  const cyl = (rt: number, rb: number, h: number, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0, seg = SEG): THREE.BufferGeometry =>
    at(new THREE.CylinderGeometry(rt, rb, h, seg), x, y, z, rx, ry, rz);
  const sph = (r: number, x: number, y: number, z: number, sy = 1): THREE.BufferGeometry => {
    const g = new THREE.SphereGeometry(r, SEG, Math.max(4, Math.round(SEG * 0.7)));
    if (sy !== 1) g.scale(1, sy, 1);
    return at(g, x, y, z);
  };
  const cone = (r: number, h: number, x: number, y: number, z: number, seg = SEG): THREE.BufferGeometry =>
    at(new THREE.ConeGeometry(r, h, seg), x, y, z);

  const put = putter(group, vcMat, INK);
  const fput = putter(front, vcMat, INK);
  const rput = putter(roof, vcMat, INK);
  const pput = putter(porchRoof, vcMat, INK);

  // ── surfaces ───────────────────────────────────────────────────────────────
  const surfaces: THREE.Mesh[] = [];
  function surface(kind: KgwSurfaceKind, w: number, d: number, parent: THREE.Object3D, x: number, y: number, z: number, yaw = 0, cut = false): void {
    const g = new THREE.PlaneGeometry(w, d);
    g.rotateX(-Math.PI / 2);
    geos.push(g);
    const m = new THREE.Mesh(g, surfMat);
    m.name = `kgw-surface-${kind}`;
    m.position.set(x, y, z);
    m.rotation.y = yaw;
    m.userData.kgwSurface = kind;
    // Hidden with the front wall by setCutaway: the scene may want to hide what rests on it too.
    if (cut) m.userData.kgwCutaway = true;
    parent.add(m);
    surfaces.push(m);
  }

  // ── stone ──────────────────────────────────────────────────────────────────
  /** A mortar core with fieldstones on the listed faces (PX | NX | PZ | NZ). */
  function stoneBox(p: Put, x0: number, x1: number, y0: number, y1: number, z0: number, z1: number, faces: number): void {
    p(box(x1 - x0, y1 - y0, z1 - z0, (x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2), MORTAR);
    const rowH = lo ? 0.3 : 0.2, wMin = lo ? 0.36 : 0.18, wVar = lo ? 0.2 : 0.16;
    const face = (alongX: boolean, fixed: number, sign: number, a0: number, a1: number): void => {
      let row = 0;
      for (let y = y0; y < y1 - 0.04; row++) {
        const h = Math.min(rowH * (0.8 + rnd() * 0.4), y1 - y);
        let a = a0;
        let first = true;
        while (a < a1 - 0.03) {
          let w = wMin + rnd() * wVar;
          if (first && row % 2) w *= 0.5; // stagger the joints
          first = false;
          w = Math.min(w, a1 - a);
          const depth = 0.06 + rnd() * 0.03;
          const n = fixed + sign * (0.03 - depth / 2);
          const sw = Math.max(0.03, w - 0.025), sh = Math.max(0.03, h - 0.025);
          const c = shade(STONES[Math.floor(rnd() * STONES.length)] ?? MORTAR, rnd, 0.08);
          const cx = a + w / 2, cy = y + h / 2;
          // Hundreds of stones: plain boxes when lo, else one-segment rounded boxes (RSEG would triple the vertices).
          const sr = Math.min(0.02, Math.min(sw, sh) / 2 - 0.002);
          const g = alongX
            ? (lo ? box(sw, sh, depth, cx, cy, n) : at(kit.roundedBox(sw, sh, depth, 1, sr), cx, cy, n))
            : (lo ? box(depth, sh, sw, n, cy, cx) : at(kit.roundedBox(depth, sh, sw, 1, sr), n, cy, cx));
          p(g, c, K_STONE);
          a += w;
        }
        y += h;
      }
    };
    if (faces & PZ) face(true, z1, 1, x0, x1);
    if (faces & NZ) face(true, z0, -1, x0, x1);
    if (faces & PX) face(false, x1, 1, z0, z1);
    if (faces & NX) face(false, x0, -1, z0, z1);
  }

  // ── walls ──────────────────────────────────────────────────────────────────
  /** A wall slab between ua..ub (wall-local u), split around the holes it crosses. */
  function slab(p: Put, c: THREE.ColorRepresentation, ua: number, ub: number, ya: number, yb: number, na: number, nb: number, holes: readonly Hole[]): void {
    const cuts = [ua, ub];
    for (const h of holes) {
      if (h.u0 > ua && h.u0 < ub) cuts.push(h.u0);
      if (h.u1 > ua && h.u1 < ub) cuts.push(h.u1);
    }
    cuts.sort((p1, p2) => p1 - p2);
    for (let i = 0; i + 1 < cuts.length; i++) {
      const a = cuts[i]!, b = cuts[i + 1]!;
      if (b - a < 1e-4) continue;
      const mid = (a + b) / 2;
      const h = holes.find((k) => mid > k.u0 && mid < k.u1);
      const spans: [number, number][] = h ? [[ya, Math.min(yb, h.y0)], [Math.max(ya, h.y1), yb]] : [[ya, yb]];
      for (const [s0, s1] of spans) if (s1 - s0 > 1e-4) p(box(b - a, s1 - s0, nb - na, mid, (s0 + s1) / 2, (na + nb) / 2), c);
    }
  }

  function mkWall(parent: THREE.Object3D, tx: number, tz: number, yaw: number, side: boolean, isFront: boolean, holes: Hole[]): Wall {
    const m = xform(tx, 0, tz, yaw);
    return { m, parent, yaw, side, front: isFront, holes, put: putter(parent, vcMat, INK, m), glow: putter(parent, windowMat, 0, m) };
  }
  const winHole = (uc: number): Hole => ({ u0: uc - WIN_W / 2, u1: uc + WIN_W / 2, y0: WIN_Y0, y1: WIN_Y1 });
  // Wall-local frame: u along the wall, n outward from the inner face. Front u = x, back u = -x, right u = -z, left u = z.
  const frontWall = mkWall(front, 0, IZ, 0, false, true, [{ u0: -DOOR_W / 2, u1: DOOR_W / 2, y0: F - 0.3, y1: F + DOOR_H }, winHole(-2.05), winHole(2.05)]);
  // The right wall opens into the workshop wing (u = -z there).
  const wingDoor: Hole = { u0: -WDOOR_Z - DOOR_W / 2, u1: -WDOOR_Z + DOOR_W / 2, y0: F - 0.3, y1: F + DOOR_H };
  const walls: Wall[] = [
    frontWall,
    mkWall(group, 0, -IZ, Math.PI, false, false, []),
    mkWall(group, IX, 0, Math.PI / 2, true, false, [wingDoor]),
    mkWall(group, -IX, 0, -Math.PI / 2, true, false, [winHole(1.3)]),
  ];

  const logPiece = (p: Put, a: number, b: number, yc: number): void => {
    if (b - a < 0.05) return;
    const r = LOG_R * (0.95 + rnd() * 0.07);
    p(cyl(r, r, b - a, (a + b) / 2, yc, 0.12, 0, 0, Math.PI / 2), shade(P.wall, rnd, 0.07), K_LOG);
  };

  /** A wall's skins between the inner (ui0..ui1) and outer (uo0..uo1) ends, up to `top`; Ozarks logs run la..lb. */
  function shell(w: Wall, ui0: number, ui1: number, uo0: number, uo1: number, top: number, la: number, lb: number): void {
    if (island) {
      slab(w.put, P.lining, ui0, ui1, F, top, 0, 0.04, w.holes);
      slab(w.put, P.wall, uo0, uo1, F - 0.18, top, 0.04, 0.2, w.holes);
      // clapboard: a lap at each course's foot, on the shader's 0.18 board lines (every other one when lo)
      const step = lo ? 0.36 : 0.18;
      for (let y = Math.ceil((F - 0.17) / step) * step; y < top - 0.19; y += step) slab(w.put, P.batten, uo0, uo1, y, y + 0.03, 0.2, NOUT - 0.003, w.holes);
      slab(w.put, P.trim, uo0, uo1, top - 0.16, top, 0.2, NOUT + 0.01, []);
    } else if (florida) {
      slab(w.put, P.lining, ui0, ui1, F, top, 0, 0.04, w.holes);
      slab(w.put, P.wall, uo0, uo1, F - 0.18, top, 0.04, 0.2, w.holes);
      const step = lo ? 0.72 : 0.36;
      for (let u = uo0 + 0.2; u < uo1 - 0.12; u += step) slab(w.put, P.batten, u - 0.025, u + 0.025, F - 0.18, top - 0.16, 0.2, NOUT, w.holes);
      slab(w.put, P.trim, uo0, uo1, top - 0.16, top, 0.2, NOUT + 0.01, []);
    } else {
      slab(w.put, P.batten, uo0, uo1, F - 0.15, top, 0.04, 0.2, w.holes); // chinking behind the logs
      for (let k = 0; ; k++) {
        const yc = F + (w.side ? 0.135 : 0) + k * 0.27;
        if (yc > top) break;
        let a = la;
        const cut = w.holes.filter((h) => yc + LOG_R > h.y0 && yc - LOG_R < h.y1).sort((h1, h2) => h1.u0 - h2.u0);
        for (const h of cut) { logPiece(w.put, a, h.u0, yc); a = h.u1; }
        logPiece(w.put, a, lb, yc);
      }
    }
  }

  for (const w of walls) {
    const uo = w.side ? IZ : HX, ui = w.side ? IZ : IX;
    const ul = w.side ? 2.95 : 3.75; // log ends cross past the corners, side courses offset half a log
    shell(w, -ui, ui, -uo, uo, WT, -ul, ul);
  }

  if (framed) { // corner boards
    for (const sx of [-1, 1]) {
      for (const sz of [-1, 1]) {
        const p = sz > 0 ? fput : put;
        p(box(0.17, WT - F + 0.18, 0.17, sx * (HX - 0.06), (WT + F - 0.18) / 2, sz * (HZ - 0.06)), P.trim);
      }
    }
  }

  function curtains(w: Wall, u0: number, u1: number): void {
    const top = WIN_Y1 + 0.12, n = NIN - 0.06, uc = (u0 + u1) / 2;
    w.put(cyl(0.012, 0.012, u1 - u0 + 0.44, uc, top + 0.03, n, 0, 0, Math.PI / 2, 6), IRON);
    w.put(box(u1 - u0 + 0.36, 0.14, 0.025, uc, top - 0.04, n - 0.01), P.curtain);
    const h = top - (SILL_Y + 0.06), strips = lo ? 1 : 3, sw = 0.3 / strips;
    for (const side of [-1, 1]) {
      const edge = side < 0 ? u0 : u1;
      const a = edge - side * 0.16; // panels hang mostly beside the glass so the sill stays clear
      for (let i = 0; i < strips; i++) {
        const c = a + side * (i + 0.5) * sw;
        w.put(box(sw + 0.006, h, 0.02, c, top - h / 2, n + (i % 2 ? -0.022 : 0)), i % 2 ? P.curtainDark : P.curtain);
      }
      w.put(box(0.33, 0.04, 0.05, a + side * 0.15, SILL_Y + 0.42, n - 0.01), P.curtainDark); // tie-back
    }
  }

  function windowAt(w: Wall, uc: number): void {
    const u0 = uc - WIN_W / 2, u1 = uc + WIN_W / 2, ym = (SILL_Y + WIN_Y1) / 2, ph = WIN_Y1 - SILL_Y;
    const nd = NOUT - NIN + 0.02, nm = (NOUT + NIN) / 2;
    const jc = framed ? P.trim : P.woodDark;
    w.put(box(0.05, ph + 0.04, nd, u0 + 0.025, ym, nm), jc);
    w.put(box(0.05, ph + 0.04, nd, u1 - 0.025, ym, nm), jc);
    w.put(box(WIN_W, 0.05, nd, uc, WIN_Y1 - 0.025, nm), jc);
    // One board: the ledge inside (0.15 deep) and the nose outside.
    w.put(box(WIN_W + 0.16, 0.04, nd + 0.2, uc, SILL_Y - 0.02, nm - 0.04), jc);
    w.put(box(WIN_W + 0.08, 0.08, 0.025, uc, SILL_Y - 0.08, NIN - 0.0125), jc);
    // The pane faces out only: lit from outside, see-through from inside.
    w.glow(at(new THREE.PlaneGeometry(WIN_W - 0.06, ph - 0.03), uc, ym, 0.12), 0xffffff);
    const mc = framed ? P.trim : P.wood;
    w.put(box(0.035, ph, 0.05, uc, ym, 0.12), mc);
    w.put(box(WIN_W - 0.06, 0.035, 0.05, uc, ym, 0.12), mc);
    if (framed) {
      w.put(box(0.1, ph + 0.16, 0.03, u0 - 0.05, ym + 0.02, NOUT + 0.015), P.trim);
      w.put(box(0.1, ph + 0.16, 0.03, u1 + 0.05, ym + 0.02, NOUT + 0.015), P.trim);
      w.put(box(WIN_W + 0.32, 0.13, 0.035, uc, WIN_Y1 + 0.08, NOUT + 0.017), P.trim);
      if (island) {
        w.put(box(WIN_W + 0.4, 0.035, 0.07, uc, WIN_Y1 + 0.163, NOUT + 0.035), P.trim); // drip cap over the head
        // louvered shutters on every tier: a dark back, stiles and rails, slats tilted to shed the rain
        const sh = ph + 0.1, n0 = NOUT + 0.03, n1 = n0 + 0.012, nl = lo ? 6 : 12;
        const yb = ym - sh / 2 + 0.05, inner = sh - 0.1;
        for (const s of [-1, 1]) {
          const su = s < 0 ? u0 - 0.27 : u1 + 0.27;
          w.put(box(0.3, sh, 0.012, su, ym, n0), SHUTTER_DARK);
          for (const e of [-1, 1]) {
            w.put(box(0.045, sh, 0.035, su + e * 0.1275, ym, n1), SHUTTER);
            w.put(box(0.21, 0.05, 0.035, su, ym + e * (sh / 2 - 0.025), n1), SHUTTER);
          }
          if (!lo) w.put(box(0.21, 0.04, 0.035, su, ym, n1), SHUTTER);
          for (let i = 0; i < nl; i++) {
            const y = yb + (i + 0.5) * (inner / nl);
            if (!lo && Math.abs(y - ym) < 0.03) continue;
            w.put(box(0.21, 0.012, 0.04, su, y, n1, 0.6), SHUTTER);
          }
        }
      } else if (hi) {
        for (const s of [-1, 1]) {
          const su = s < 0 ? u0 - 0.27 : u1 + 0.27;
          w.put(box(0.32, ph + 0.1, 0.03, su, ym, NOUT + 0.04), P.door);
          for (let i = 0; i < 7; i++) w.put(box(0.26, 0.02, 0.012, su, SILL_Y + 0.12 + i * 0.13, NOUT + 0.058), P.wall);
        }
      }
    }
    curtains(w, u0, u1);
    const nIn = NIN - 0.14, nOut = 0.09;
    const c = new THREE.Vector3(uc, SILL_Y, (nIn + nOut) / 2).applyMatrix4(w.m);
    surface("sill", WIN_W - 0.08, nOut - nIn, w.parent, c.x, c.y, c.z, w.yaw, w.front);
  }

  windowAt(frontWall, -2.05);
  windowAt(frontWall, 2.05);
  windowAt(walls[3]!, 1.3);

  /** A conch shell lying on y at x/z: a faceted spire turned by yaw and a pink flared lip. */
  const conch = (p: Put, x: number, y: number, z: number, yaw: number, s: number): void => {
    const g = new THREE.ConeGeometry(0.045 * s, 0.14 * s, lo ? 5 : 7);
    g.rotateZ(-Math.PI / 2); // the spire's tip along +x
    g.translate(0.03 * s, 0.036 * s, 0);
    g.rotateY(yaw);
    g.translate(x, y, z);
    p(g, SHELL);
    const l = new THREE.SphereGeometry(0.05 * s, lo ? 6 : 9, lo ? 4 : 6);
    l.scale(1.1, 0.72, 0.9);
    l.translate(-0.045 * s, 0.034 * s, 0.012 * s);
    l.rotateY(yaw);
    l.translate(x, y, z);
    p(l, SHELL_IN);
  };
  if (island) { // shells and a starfish on the front windows' outer sills, past the glass
    conch(frontWall.put, -2.3, SILL_Y, 0.215, 0.5, 1);
    const star = new THREE.ExtrudeGeometry(starShape(0.06, 0.022, 5), { depth: 0.012, bevelEnabled: false, curveSegments: 1 });
    frontWall.put(at(star, -1.82, SILL_Y, 0.215, -Math.PI / 2, 0, 0.7), STARFISH);
    conch(frontWall.put, 2.28, SILL_Y, 0.215, 2.7, 0.85);
  }

  /** Jambs, head and threshold through the wall around a doorway at u = uc; framed styles case it outside (and inside). */
  function doorway(w: Wall, uc: number, inside: boolean): void {
    const hw = DOOR_W / 2;
    const nd = NOUT - NIN + 0.04, nm = (NOUT + NIN) / 2, jc = framed ? P.trim : P.woodDark;
    w.put(box(0.07, DOOR_H + 0.08, nd, uc - hw - 0.035, F + (DOOR_H + 0.08) / 2, nm), jc);
    w.put(box(0.07, DOOR_H + 0.08, nd, uc + hw + 0.035, F + (DOOR_H + 0.08) / 2, nm), jc);
    w.put(box(DOOR_W + 0.14, 0.08, nd, uc, F + DOOR_H + 0.04, nm), jc);
    w.put(box(DOOR_W, 0.03, nd, uc, F + 0.015, nm), P.woodDark);
    if (!framed) return;
    const faces: readonly (readonly [number, number])[] = inside ? [[NOUT, 1], [NIN, -1]] : [[NOUT, 1]];
    for (const [n, s] of faces) {
      w.put(box(0.12, DOOR_H + 0.16, 0.03, uc - hw - 0.1, F + (DOOR_H + 0.16) / 2, n + s * 0.015), P.trim);
      w.put(box(0.12, DOOR_H + 0.16, 0.03, uc + hw + 0.1, F + (DOOR_H + 0.16) / 2, n + s * 0.015), P.trim);
      w.put(box(DOOR_W + 0.36, 0.14, 0.035, uc, F + DOOR_H + 0.13, n + s * 0.017), P.trim);
    }
  }
  doorway(walls[2]!, -WDOOR_Z, true);

  // ── door (open, swung in against the inner front wall) ─────────────────────
  {
    const w = frontWall, hw = DOOR_W / 2;
    doorway(w, 0, false);
    const dm = new THREE.Matrix4().multiplyMatrices(w.m, xform(-hw + 0.03, F + 0.015, NIN + 0.03, 1.66));
    const d = putter(front, vcMat, INK, dm);
    const dw = DOOR_W - 0.06, dh = DOOR_H - 0.03;
    if (florida) {
      d(box(dw, dh, 0.045, dw / 2, dh / 2, 0), P.door);
      const groove = new THREE.Color(P.door).offsetHSL(0, 0, -0.08);
      for (let i = 1; i < 5; i++) d(box(0.012, dh - 0.04, 0.004, (i * dw) / 5, dh / 2, 0.024), groove, K_PAINT);
      for (const y of [0.25, dh / 2, dh - 0.25]) d(box(dw - 0.08, 0.12, 0.025, dw / 2, y, -0.035), P.door);
      d(box(0.1, 0.95, 0.025, dw / 2, dh * 0.37, -0.035, 0, 0, -0.72), P.door);
      d(box(0.1, 0.95, 0.025, dw / 2, dh * 0.63, -0.035, 0, 0, -0.72), P.door);
    } else if (island) { // a cottage door: stiles and rails, a louvered lower panel, six lights above
      const st = 0.11, iw = dw - 2 * st, lt = 0.2, lb = 0.88, gt = dh - 0.11, gb = 1.02;
      for (const x of [st / 2, dw - st / 2]) d(box(st, dh, 0.045, x, dh / 2, 0), P.door);
      d(box(iw, lt, 0.045, dw / 2, lt / 2, 0), P.door);
      d(box(iw, gb - lb, 0.045, dw / 2, (lb + gb) / 2, 0), P.door);
      d(box(iw, dh - gt, 0.045, dw / 2, (gt + dh) / 2, 0), P.door);
      const nl = lo ? 6 : 10;
      for (let i = 0; i < nl; i++) d(box(iw, 0.012, 0.045, dw / 2, lt + (i + 0.5) * ((lb - lt) / nl), 0, 0.65), P.door);
      putter(front, glassMat, 0, dm)(box(iw, gt - gb, 0.006, dw / 2, (gb + gt) / 2, 0), 0xffffff);
      d(box(0.025, gt - gb, 0.03, dw / 2, (gb + gt) / 2, 0), P.trim);
      for (const k of [1, 2]) d(box(iw, 0.025, 0.03, dw / 2, gb + (k * (gt - gb)) / 3, 0), P.trim);
    } else {
      const pw = dw / 5;
      for (let i = 0; i < 5; i++) d(box(pw - 0.008, dh, 0.05, (i + 0.5) * pw, dh / 2, 0), shade(P.door, rnd, 0.06), K_WOOD);
      for (const y of [0.3, dh - 0.3]) d(box(0.62, 0.05, 0.012, 0.31, y, 0.031), IRON);
      for (const y of [0.3, dh - 0.3]) d(box(dw - 0.06, 0.12, 0.025, dw / 2, y, -0.037), P.door);
      d(at(new THREE.TorusGeometry(0.045, 0.008, 4, 10), dw - 0.1, 1.0, 0.04), IRON);
    }
    d(sph(0.032, dw - 0.08, 0.98, 0.05), BRASS);
    d(sph(0.032, dw - 0.08, 0.98, -0.05), BRASS);
  }

  // ── floor and rug ──────────────────────────────────────────────────────────
  put(box(2 * HX, 0.2, 2 * HZ, 0, F - 0.1, 0), P.floor);
  if (floorMat) putter(group, floorMat, 0)(at(new THREE.PlaneGeometry(2 * IX, 2 * IZ), 0, F + 0.004, 0, -Math.PI / 2), 0xffffff);
  const rugPut = putter(group, rugMat, 0);
  const rug = (rx: number, rz: number, x: number, z: number): void => {
    const g = new THREE.CircleGeometry(1, lo ? 28 : 56);
    g.rotateX(-Math.PI / 2);
    g.scale(rx, 1, rz);
    g.translate(x, F + 0.01, z);
    rugPut(g, 0xffffff);
  };
  rug(1.2, 0.8, -0.45, -0.35);
  if (hi) rug(0.42, 0.28, 0, 2.08); // a door mat

  surface("floor", 2 * IX, 2 * IZ, group, 0, F, 0);

  // ── hearth: stove (florida, island) or stone fireplace (ozarks), back wall left of center ──
  let flame: THREE.Mesh | null = null;
  const firePut = putter(group, fireMat, 0);
  const candle = (x: number, y: number, z: number): void => {
    put(cyl(0.04, 0.045, 0.015, x, y + 0.0075, z), BRASS);
    put(cyl(0.012, 0.012, 0.11, x, y + 0.07, z), BRASS);
    put(cyl(0.03, 0.02, 0.02, x, y + 0.13, z), BRASS);
    put(cyl(0.018, 0.018, 0.12, x, y + 0.2, z), 0xf1e6c8);
  };
  let fireY: number, fireZ: number;
  if (framed) {
    const sz = -1.85;
    put(rbox(1.8, 0.04, 1.1, 0.01, FIRE_X, F + 0.02, -1.95), island ? 0xcfc3ad : 0x9a4b38); // hearth pad
    // a heat shield on the back wall: glazed tiles, white and sea blue (island), or brick
    if (island) {
      put(box(1.4, 1.3, 0.02, FIRE_X, F + 0.69, -IZ + 0.01), lo ? TILE_W : 0xcfd6d4, K_PLAIN);
      if (!lo) {
        for (let row = 0; row < 7; row++) {
          for (let col = 0; col < 7; col++) {
            const blue = (row + col) % 2 === 0 && row % 3 !== 1;
            put(box(0.188, 0.174, 0.012, FIRE_X - 0.6 + col * 0.2, F + 0.133 + row * 0.186, -IZ + 0.026), blue ? TILE_B : TILE_W, K_PLAIN);
          }
        }
      }
    } else if (lo) put(box(1.4, 1.3, 0.03, FIRE_X, F + 0.69, -IZ + 0.015), 0xa85a40);
    else {
      put(box(1.4, 1.3, 0.02, FIRE_X, F + 0.69, -IZ + 0.01), 0xcfc3ad);
      for (let row = 0; row < 12; row++) {
        const y = F + 0.08 + row * 0.105;
        for (let b = -1; b < 6; b++) {
          const x0 = Math.max(-2.0, -2.0 + b * 0.24 + (row % 2) * 0.12), x1 = Math.min(-0.6, x0 + 0.225);
          if (x1 - x0 < 0.04) continue;
          put(box(x1 - x0, 0.09, 0.02, (x0 + x1) / 2, y, -IZ + 0.025), shade(0xa85a40, rnd, 0.1), K_STONE);
        }
      }
    }
    for (const lx of [-0.27, 0.27]) for (const lz of [-0.21, 0.21]) put(cyl(0.03, 0.022, 0.2, FIRE_X + lx, F + 0.14, sz + lz), IRON);
    put(rbox(0.7, 0.48, 0.55, 0.04, FIRE_X, F + 0.48, sz), IRON);
    put(rbox(0.78, 0.04, 0.63, 0.01, FIRE_X, F + 0.74, sz), 0x222226);
    put(rbox(0.38, 0.28, 0.03, 0.01, FIRE_X, F + 0.46, -1.565), 0x3a3a40);
    firePut(at(new THREE.PlaneGeometry(0.24, 0.12), FIRE_X, F + 0.48, -1.548), FLAME_OUT);
    halos.push({ x: FIRE_X, y: F + 0.48, z: -1.47, s: 0.75 });
    firePut(at(new THREE.PlaneGeometry(0.3, 0.018), FIRE_X, F + 0.29, -1.548), EMBER); // draft slot
    for (const bx of [-0.06, 0.06]) put(box(0.012, 0.13, 0.01, FIRE_X + bx, F + 0.48, -1.544), IRON);
    put(box(0.05, 0.02, 0.03, FIRE_X + 0.15, F + 0.46, -1.54), BRASS);
    put(box(0.5, 0.03, 0.06, FIRE_X, F + 0.27, -1.56), IRON);
    // stovepipe: up, an elbow, back through the wall, then up the outside past the eave
    put(cyl(0.095, 0.095, 0.05, FIRE_X, F + 0.785, -1.95), IRON);
    put(cyl(0.075, 0.075, 0.33, FIRE_X, F + 0.925, -1.95), IRON);
    put(sph(0.08, FIRE_X, F + 1.1, -1.95), IRON);
    put(cyl(0.075, 0.075, 0.55, FIRE_X, F + 1.1, -2.225, Math.PI / 2), IRON);
    put(cyl(0.12, 0.12, 0.02, FIRE_X, F + 1.1, -IZ + 0.01, Math.PI / 2), 0x55555c);
    put(cyl(0.075, 0.075, 0.5, FIRE_X, F + 1.1, -2.95, Math.PI / 2), IRON);
    put(sph(0.08, FIRE_X, F + 1.1, -3.2), IRON);
    const pipeTop = ROOF_TOP + 0.45;
    put(cyl(0.075, 0.075, pipeTop - (F + 1.1), FIRE_X, (pipeTop + F + 1.1) / 2, -3.2), IRON);
    put(cone(0.17, 0.14, FIRE_X, pipeTop + 0.15, -3.2), IRON);
    put(box(0.04, 0.04, 0.5, FIRE_X, 2.45, -2.95), IRON);
    // mantle shelf on the wall above the stove
    put(rbox(1.8, 0.04, 0.28, 0.01, FIRE_X, F + 1.4, -2.36), P.woodLight);
    for (const bx of [-0.8, 0.8]) put(box(0.04, 0.18, 0.2, FIRE_X + bx, F + 1.29, -2.4), P.wood);
    surface("mantle", 1.7, 0.24, group, FIRE_X, F + 1.42, -2.36);
    candle(-2.05, F + 1.42, -2.36);
    candle(-0.55, F + 1.42, -2.36);
    if (!lo) { // kettle on the stove top
      const kx = -1.08, kz = -1.72, ky = F + 0.76;
      put(cyl(0.075, 0.1, 0.11, kx, ky + 0.055, kz), 0x5a7fa0);
      put(cyl(0.035, 0.06, 0.03, kx, ky + 0.125, kz), 0x5a7fa0);
      put(sph(0.015, kx, ky + 0.145, kz), IRON);
      put(at(new THREE.ConeGeometry(0.02, 0.1, 6), kx + 0.11, ky + 0.09, kz, 0, 0, -0.9), 0x5a7fa0);
      const hg = new THREE.TorusGeometry(0.07, 0.007, 4, 10, Math.PI);
      put(at(hg, kx, ky + 0.12, kz), IRON);
    }
    fireY = F + 0.42;
    fireZ = -1.4;
  } else {
    const z0 = -IZ, z1 = -1.95;
    stoneBox(put, -2.2, -1.7, F, F + 1.3, z0, z1, PZ | NX);
    stoneBox(put, -0.9, -0.4, F, F + 1.3, z0, z1, PZ | PX);
    stoneBox(put, -1.7, -0.9, F + 0.75, F + 1.3, z0, z1, PZ);
    stoneBox(put, -1.95, -0.65, F + 1.42, WT, z0, -2.05, PZ | PX | NX); // chimney breast
    // firebox, sooted
    put(box(0.8, 0.75, 0.15, FIRE_X, F + 0.375, -2.425), 0x1c1612);
    put(box(0.8, 0.08, 0.4, FIRE_X, F + 0.04, -2.15), 0x2a221c);
    put(box(0.01, 0.67, 0.4, -1.695, F + 0.41, -2.15), 0x2a221c);
    put(box(0.01, 0.67, 0.4, -0.905, F + 0.41, -2.15), 0x2a221c);
    put(box(0.8, 0.01, 0.55, FIRE_X, F + 0.745, -2.22), 0x2a221c);
    put(box(0.9, 0.05, 0.03, FIRE_X, F + 0.76, -1.94), IRON);
    for (const ax of [-0.25, 0.25]) {
      put(box(0.03, 0.12, 0.03, FIRE_X + ax, F + 0.14, -1.99), IRON);
      put(box(0.025, 0.025, 0.3, FIRE_X + ax, F + 0.1, -2.12), IRON);
    }
    put(cyl(0.06, 0.06, 0.6, FIRE_X, F + 0.15, -2.2, 0, 0.2, Math.PI / 2), 0x4a2f1e);
    put(cyl(0.055, 0.055, 0.55, FIRE_X, F + 0.15, -2.07, 0, -0.25, Math.PI / 2), 0x5a3a24);
    firePut(box(0.6, 0.03, 0.3, FIRE_X, F + 0.095, -2.15), EMBER);
    // hearth slabs
    for (const hx of [-0.67, 0, 0.67]) put(rbox(0.66, 0.08, 0.55, 0.02, FIRE_X + hx, F + 0.04, -1.675), shade(0x9c958a, rnd, 0.1), K_STONE);
    // mantle beam
    put(rbox(2.0, 0.12, 0.32, 0.02, FIRE_X, F + 1.36, -1.9), P.wood);
    surface("mantle", 1.85, 0.26, group, FIRE_X, F + 1.42, -1.9);
    candle(-2.15, F + 1.42, -1.9);
    candle(-0.45, F + 1.42, -1.9);
    // flames: one merged mesh so update() can lick it with a scale; each tongue flickers on its own phase in the shader
    const fg: THREE.BufferGeometry[] = [
      flameCone(0.13, 0.42, 0, 0, 0, 8, 0),
      flameCone(0.08, 0.3, -0.14, 0, 0.03, 8, 1),
      flameCone(0.08, 0.28, 0.14, 0, -0.02, 8, 2),
      flameCone(0.07, 0.26, 0, 0, 0.07, 8, 3),
    ];
    const fm = kit.merge(fg);
    for (const g of fg) g.dispose();
    halos.push({ x: FIRE_X, y: F + 0.36, z: -1.98, s: 1.1 });
    if (fm) {
      geos.push(fm);
      flame = new THREE.Mesh(fm, flameMat);
      flame.name = "kgw-cabin-flame";
      flame.position.set(FIRE_X, F + 0.16, -2.15);
      group.add(flame);
    }
    if (!lo) { // dutch oven on the hearth
      const ox = -0.62, oz = -1.62, oy = F + 0.08;
      put(cyl(0.12, 0.105, 0.13, ox, oy + 0.065, oz), IRON);
      put(cyl(0.125, 0.125, 0.02, ox, oy + 0.14, oz), 0x222226);
      put(sph(0.02, ox, oy + 0.16, oz), IRON);
      put(at(new THREE.TorusGeometry(0.12, 0.006, 4, 12, Math.PI), ox, oy + 0.13, oz), IRON);
    }
    // the fieldstone chimney outside the back wall
    stoneBox(put, -2.0, -0.6, 0, WT - 0.25, -3.3, -HZ, NZ | PX | NX);
    stoneBox(put, -1.65, -0.95, WT - 0.25, ROOF_TOP + 0.5, -3.2, -2.8, NZ | PX | NX | PZ);
    put(rbox(0.86, 0.1, 0.56, 0.02, FIRE_X, ROOF_TOP + 0.55, -3.0), 0x6f6a63);
    put(box(0.3, 0.02, 0.2, FIRE_X, ROOF_TOP + 0.6, -3.0), 0x151210);
    fireY = F + 0.42;
    fireZ = -1.55;
  }

  // woodpile beside the hearth (inside the hearth collider)
  for (let row = 0; row < 3; row++) {
    for (let i = 0; i < 3 - row; i++) {
      const x = -2.72 + 0.16 * i + 0.08 * row, y = F + 0.075 + row * 0.13;
      put(cyl(0.072, 0.072, 0.42, x, y, -2.23, Math.PI / 2), shade(0x5a3a24, rnd, 0.1), K_LOG);
    }
  }

  const fireLight = new THREE.PointLight(0xff8a3d, FIRE_I, 7, 2);
  fireLight.name = "kgw-cabin-firelight";
  fireLight.position.set(FIRE_X, fireY, fireZ);
  group.add(fireLight);
  U.uKgwFire.value.set(FIRE_X, fireY, fireZ);

  // ── bed, back-right corner, headboard on the back wall ─────────────────────
  {
    const x0 = 2.2, x1 = 3.25, z0 = -IZ, z1 = -0.85, cx = (x0 + x1) / 2;
    const bd = island ? P.trim : P.woodDark, bw = island ? P.cabinet : P.wood; // the island bed is painted white
    for (const [px, pz, ph] of [[x0 + 0.04, z0 + 0.05, 1.0], [x1 - 0.04, z0 + 0.05, 1.0], [x0 + 0.04, z1 - 0.04, 0.66], [x1 - 0.04, z1 - 0.04, 0.66]] as const) {
      put(cyl(0.035, 0.035, ph, px, F + ph / 2, pz), bd);
      put(sph(0.045, px, F + ph + 0.02, pz), bd);
    }
    put(rbox(x1 - x0 - 0.08, 0.46, 0.04, 0.015, cx, F + 0.7, z0 + 0.05), bw);
    put(box(x1 - x0, 0.06, 0.06, cx, F + 0.95, z0 + 0.05), bd);
    put(rbox(x1 - x0 - 0.08, 0.26, 0.04, 0.015, cx, F + 0.46, z1 - 0.04), bw);
    put(box(0.05, 0.12, z1 - z0 - 0.1, x0 + 0.04, F + 0.24, (z0 + z1) / 2), bd);
    put(box(0.05, 0.12, z1 - z0 - 0.1, x1 - 0.04, F + 0.24, (z0 + z1) / 2), bd);
    put(rbox(0.9, 0.16, 1.48, 0.05, cx, F + 0.32, -1.655), 0xe9e1cd);
    put(rbox(0.68, 0.11, 0.3, 0.05, cx, F + 0.455, -2.23), 0xf3eee2);
    put(box(0.94, 0.06, 0.16, cx, F + 0.43, -2.06), 0xf3eee2); // sheet turned down
    const q = putter(group, quiltMat, 0.01);
    q(box(0.96, 0.05, 1.1, cx, F + 0.425, -1.47), 0xffffff);
    q(box(0.02, 0.2, 1.1, cx - 0.49, F + 0.33, -1.47), 0xffffff);
    q(box(0.02, 0.2, 1.1, cx + 0.49, F + 0.33, -1.47), 0xffffff);
    if (!lo) { // a little night-lake painting over the bed
      put(box(0.56, 0.42, 0.03, cx, F + 1.5, -IZ + 0.015), P.woodDark);
      put(box(0.46, 0.32, 0.01, cx, F + 1.5, -IZ + 0.034), 0x2b3d66);
      put(box(0.46, 0.08, 0.012, cx, F + 1.38, -IZ + 0.036), 0x24504f);
      put(cyl(0.045, 0.045, 0.01, cx + 0.12, F + 1.58, -IZ + 0.04, Math.PI / 2), 0xf2e6b0);
    }
  }

  // ── table, chairs and the oil lamp, front-right ────────────────────────────
  {
    put(rbox(0.95, 0.05, 0.75, 0.015, TABLE_X, TABLE_Y - 0.025, TABLE_Z), P.woodLight);
    for (const lx of [-0.41, 0.41]) for (const lz of [-0.31, 0.31]) put(box(0.06, 0.47, 0.06, TABLE_X + lx, F + 0.235, TABLE_Z + lz), P.wood);
    for (const lz of [-0.31, 0.31]) put(box(0.82, 0.08, 0.03, TABLE_X, F + 0.43, TABLE_Z + lz), P.wood);
    for (const lx of [-0.41, 0.41]) put(box(0.03, 0.08, 0.6, TABLE_X + lx, F + 0.43, TABLE_Z), P.wood);
    if (!lo) put(box(0.3, 0.006, 0.72, TABLE_X - 0.15, TABLE_Y + 0.003, TABLE_Z), framed ? 0xe9dcc0 : 0xc9b48a); // runner
    surface("table", 0.85, 0.65, group, TABLE_X, TABLE_Y, TABLE_Z);

    const ladderChair = (m: THREE.Matrix4): void => {
      const p = putter(group, vcMat, INK, m);
      p(rbox(0.42, 0.04, 0.4, 0.01, 0, 0.3, 0), P.seat);
      for (const sx of [-0.18, 0.18]) {
        p(box(0.035, 0.3, 0.035, sx, 0.15, 0.17), P.wood);
        p(box(0.035, 0.78, 0.035, sx, 0.39, -0.17), P.wood);
        if (!lo) p(sph(0.025, sx, 0.79, -0.17), P.wood);
        p(box(0.025, 0.025, 0.34, sx, 0.1, 0), P.wood);
      }
      for (const y of [0.5, 0.62, 0.74]) p(box(0.34, 0.05, 0.02, 0, y, -0.17), P.wood);
      p(box(0.34, 0.025, 0.025, 0, 0.1, 0.17), P.wood);
    };
    ladderChair(xform(TABLE_X, F, 0.6, 0));
    ladderChair(xform(TABLE_X, F, 2.0, Math.PI));

    const lx = TABLE_X + 0.25, lz = TABLE_Z - 0.2, ty = TABLE_Y;
    put(cyl(0.055, 0.065, 0.02, lx, ty + 0.01, lz), BRASS);
    put(sph(0.06, lx, ty + 0.07, lz, 0.8), 0xc78a3a);
    put(cyl(0.025, 0.03, 0.03, lx, ty + 0.125, lz), BRASS);
    putter(group, glassMat, 0)(cyl(0.03, 0.04, 0.16, lx, ty + 0.22, lz), 0xffffff);
    putter(group, flameMat, 0)(flameCone(0.014, 0.05, lx, ty + 0.145, lz, 6, 9), 0xffffff, K_PLAIN);
    halos.push({ x: lx, y: ty + 0.19, z: lz, s: 0.34 });
  }
  let lampLight: THREE.PointLight | null = null;
  if (!lo) {
    lampLight = new THREE.PointLight(0xffb866, LAMP_I, 3.5, 2);
    lampLight.name = "kgw-cabin-lamplight";
    // above the chimney, not at the flame: with decay 2 a light 0.2 over the tabletop blows it out to white
    lampLight.position.set(TABLE_X + 0.25, TABLE_Y + 0.62, TABLE_Z - 0.2);
    group.add(lampLight);
  }

  // ── rocking chairs ─────────────────────────────────────────────────────────
  function rockingChair(m: THREE.Matrix4, cushion: number | null): void {
    const p = putter(group, vcMat, INK, m);
    const R = 1.0, tube = 0.02, t = 0.2;
    // the island's rocker is rattan: a woven frame and a woven back panel
    const wd = island ? RATTAN_DARK : P.woodDark, wm = island ? P.seat : P.wood;
    for (const sx of [-0.21, 0.21]) {
      const g = new THREE.TorusGeometry(R, tube, lo ? 4 : 6, lo ? 6 : 12, 0.78);
      g.rotateZ(-Math.PI / 2 - 0.39);
      g.rotateY(Math.PI / 2);
      g.translate(sx, R + tube, 0.02);
      p(g, wd);
      p(box(0.035, 0.3, 0.035, sx, 0.2, 0.17), wm);
      p(box(0.035, 0.3, 0.035, sx, 0.2, -0.15), wm);
      p(box(0.04, 0.68, 0.04, sx, 0.35 + 0.34 * Math.cos(t), -0.16 - 0.34 * Math.sin(t), -t), wm);
      p(box(0.06, 0.03, 0.44, sx * 1.12, 0.56, 0.02), wm);
      p(box(0.03, 0.2, 0.03, sx * 1.12, 0.46, 0.2), wm);
    }
    p(rbox(0.46, 0.04, 0.42, 0.012, 0, 0.36, 0.01), wm);
    if (island) p(box(0.38, 0.4, 0.02, 0, 0.36 + 0.36 * Math.cos(t), -0.16 - 0.36 * Math.sin(t), -t), P.seat);
    else for (const s of [0.22, 0.36, 0.5]) p(box(0.38, 0.05, 0.02, 0, 0.36 + s * Math.cos(t), -0.16 - s * Math.sin(t), -t), P.woodLight);
    p(rbox(0.48, 0.08, 0.035, 0.012, 0, 0.36 + 0.64 * Math.cos(t), -0.16 - 0.64 * Math.sin(t), -t), wm);
    if (cushion !== null) p(rbox(0.4, 0.05, 0.36, 0.02, 0, 0.405, 0.02), cushion);
  }
  rockingChair(xform(ROCKER_X, F, ROCKER_Z, ROCKER_YAW), lo ? null : P.cushion);

  // ── bookshelf, left wall at the back ───────────────────────────────────────
  {
    const x0 = -IX, x1 = -2.9, z0 = -2.45, z1 = -1.35, H = 1.9, cx = (x0 + x1) / 2, cz = (z0 + z1) / 2;
    put(box(0.4, H, 0.04, cx, F + H / 2, z0 + 0.02), P.wood);
    put(box(0.4, H, 0.04, cx, F + H / 2, z1 - 0.02), P.wood);
    put(box(0.02, H, z1 - z0, x0 + 0.01, F + H / 2, cz), P.woodDark);
    put(box(0.42, 0.04, z1 - z0 + 0.02, cx + 0.01, F + H - 0.02, cz), P.wood);
    put(box(0.02, 0.06, z1 - z0 - 0.08, x1 - 0.01, F + 0.03, cz), P.wood);
    const levels = [0.06, 0.5, 0.94, 1.38];
    const fill = minimal ? 0.55 : 0.85;
    for (const lv of levels) {
      put(box(0.38, 0.03, z1 - z0 - 0.08, cx, F + lv, cz), P.wood);
      const base = F + lv + 0.015;
      let zz = z0 + 0.05;
      const zEnd = z1 - 0.05;
      while (zz < zEnd) {
        const th = 0.035 + rnd() * 0.04;
        if (zz + th > zEnd) break;
        if (rnd() > fill) { zz += th + 0.03; continue; }
        const h = 0.2 + rnd() * 0.14, d = 0.22 + rnd() * 0.08;
        const bc = BOOKS[Math.floor(rnd() * BOOKS.length)] ?? 0x8c2f2a;
        put(box(d, h, th - 0.004, x1 - 0.02 - d / 2, base + h / 2, zz + th / 2), shade(bc, rnd, 0.08), K_FABRIC);
        if (!lo) put(box(0.004, 0.02, th - 0.008, x1 - 0.019, base + h * 0.8, zz + th / 2), 0xd9b45a);
        zz += th;
      }
    }
    surface("shelf", 0.36, 1.0, group, cx, F + H, cz);
  }

  // ── kitchen counter, left wall front half, under the left window ───────────
  {
    const z0 = 0.33, z1 = 2.32, cz = (z0 + z1) / 2, top = F + 0.64;
    put(box(0.5, 0.56, z1 - z0 - 0.04, -3.05, F + 0.32, cz), P.cabinet);
    put(box(0.46, 0.04, z1 - z0 - 0.1, -3.07, F + 0.02, cz), P.woodDark);
    put(rbox(0.56, 0.05, z1 - z0, 0.012, -3.02, top - 0.025, cz), P.woodLight);
    const dz = (z1 - z0 - 0.08) / 3;
    for (let i = 0; i < 3; i++) {
      const z = z0 + 0.04 + (i + 0.5) * dz;
      put(box(0.02, 0.44, dz - 0.04, -2.795, F + 0.33, z), new THREE.Color(P.cabinet).offsetHSL(0, 0, 0.04), kindOf(P.cabinet));
      put(sph(0.018, -2.778, F + 0.46, z + dz * 0.3), BRASS);
    }
    put(box(0.03, 0.18, z1 - z0, -IX + 0.015, top + 0.09, cz), P.cabinet);
    surface("counter", 0.5, 1.9, group, -3.02, top, cz);
    // cast-iron skillet, handle out over the edge
    put(cyl(0.13, 0.11, 0.045, -3.0, top + 0.0225, 0.62), IRON);
    put(cyl(0.115, 0.115, 0.005, -3.0, top + 0.045, 0.62), 0x1c1c20);
    put(box(0.22, 0.025, 0.04, -2.77, top + 0.035, 0.62, 0, 0, 0.12), IRON);
    const jar = (x: number, y: number, z: number, h: number, c: number): void => {
      put(cyl(0.045, 0.045, h - 0.03, x, y + (h - 0.03) / 2, z, 0, 0, 0, lo ? 6 : 10), c);
      put(cyl(0.035, 0.04, 0.02, x, y + h - 0.02, z, 0, 0, 0, lo ? 6 : 10), 0xbfd4cc);
      put(cyl(0.04, 0.04, 0.015, x, y + h - 0.0075, z, 0, 0, 0, lo ? 6 : 10), 0xc9b98a);
    };
    jar(-3.15, top, 2.1, 0.2, 0xe59a3c);
    jar(-3.0, top, 2.2, 0.17, 0x7a9a3a);
    jar(-3.13, top, 1.96, 0.16, 0x5a2a4a);

    // ── wall shelf, two boards on the right wall above the table ─────────────
    for (const yb of [1.25, 1.62]) {
      put(box(0.26, 0.03, 1.2, 3.17, F + yb - 0.015, 1.45), P.woodLight);
      for (const bz of [0.95, 1.95]) put(box(0.03, 0.2, 0.025, 3.21, F + yb - 0.1, bz, 0, 0, -0.7), P.wood);
      surface("shelf", 0.22, 1.12, group, 3.18, F + yb, 1.45);
    }
    jar(3.18, F + 1.25, 1.95, 0.13, 0xc84a3a);
    put(cyl(0.06, 0.07, 0.12, 3.18, F + 1.62 + 0.06, 0.98), 0xd9cfb8);
    put(cyl(0.062, 0.066, 0.02, 3.18, F + 1.62 + 0.08, 0.98), 0x3f5f8c);
  }

  // ── peg rail with a hat and scarf (left wall, by the rocker) ───────────────
  if (!lo) {
    put(box(0.03, 0.08, 1.1, -IX + 0.015, F + 1.55, -0.55), P.wood);
    for (const pz of [-1.0, -0.55, -0.1]) put(cyl(0.012, 0.012, 0.1, -IX + 0.07, F + 1.55, pz, 0, 0, Math.PI / 2, 6), P.woodDark);
    put(cyl(0.17, 0.17, 0.015, -IX + 0.09, F + 1.45, -0.55, 0, 0, Math.PI / 2), 0xd8bd7a);
    put(cyl(0.085, 0.095, 0.09, -IX + 0.13, F + 1.45, -0.55, 0, 0, Math.PI / 2), 0xd8bd7a);
    put(box(0.02, 0.45, 0.08, -IX + 0.09, F + 1.32, -1.0), florida ? 0xc0584a : island ? P.cushion : 0x3f6e8c);
  }
  if (hi) { // broom by the door
    put(cyl(0.012, 0.012, 1.1, -0.9, F + 0.62, 2.38, 0.08), P.woodLight);
    put(cone(0.09, 0.3, -0.9, F + 0.12, 2.34, 8), 0xd8c27a);
  }

  // ── underpinning, porch, steps ─────────────────────────────────────────────
  const POST_X = [-3.42, -1.0, 1.0, 3.42];
  if (florida) {
    for (const x of [-3.3, -1.1, 1.1, 3.3]) for (const z of [-2.5, 0, 2.5, 4.35]) put(box(0.26, F - 0.2, 0.26, x, (F - 0.2) / 2, z), shade(0x9a5a45, rnd, 0.08), K_STONE);
    put(box(2 * HX, 0.16, 4.5 - HZ, 0, F - 0.13, (HZ + 4.5) / 2), P.woodDark);
  } else if (island) {
    // weathered round pilings under the house, the wing and the porch, standing proud of a white lattice skirt that
    // closes the dark crawl space between them
    const top = F - 0.2, ix = HX - 0.09, iz = HZ - 0.09, wx = WHX - 0.09, pz = 4.5 - 0.09;
    const piles: readonly (readonly [number, number])[] = [
      [-ix, -iz], [-1.1, -iz], [1.1, -iz], [HX, -iz], [5.8, -iz], [wx, -iz], [-ix, 0], [-ix, iz], [-ix, pz],
      [-1.0, pz], [1.0, pz], [ix, pz], [HX, iz], [5.8, iz], [wx, iz], [wx, 0],
    ];
    for (const [x, z] of piles) put(cyl(0.1, 0.115, top + 0.08, x, (top - 0.08) / 2, z), shade(PILING, rnd, 0.08), K_LOG);
    const ly0 = 0.045, ly1 = top - 0.045, lh = ly1 - ly0, sp = minimal ? 0.3 : lo ? 0.2 : 0.14;
    /** A skirt run from a to b along x (or z) on the line `fixed`, `out` the outward sign: a dark backing, white
     *  rails, and diagonal slats both ways, clipped to the panel. */
    const skirt = (a: number, b: number, fixed: number, alongX: boolean, out: number): void => {
      const len = b - a, mid = (a + b) / 2;
      const rail = (y: number, h: number, depth: number, off: number, c: number): void =>
        put(alongX ? box(len, h, depth, mid, y, fixed + out * off) : box(depth, h, len, fixed + out * off, y, mid), c, c === LATTICE_BACK ? K_PLAIN : K_PAINT);
      rail(top / 2, top, 0.02, -0.05, LATTICE_BACK);
      rail(ly0 / 2, ly0, 0.035, 0.008, P.trim);
      rail((ly1 + top) / 2, top - ly1, 0.035, 0.008, P.trim);
      for (const dir of [1, -1]) {
        const c0 = dir > 0 ? -lh : 0; // slats on s - t = c (rising) or s + t = c (falling)
        for (let c = c0 + sp / 2; c < c0 + len + lh; c += sp) {
          const t0 = dir > 0 ? Math.max(0, -c) : Math.max(0, c - len);
          const t1 = dir > 0 ? Math.min(lh, len - c) : Math.min(lh, c);
          if (t1 - t0 < 0.03) continue;
          const tm = (t0 + t1) / 2, s = a + (dir > 0 ? c + tm : c - tm), y = ly0 + tm, L = (t1 - t0) * Math.SQRT2;
          const n = fixed + out * (dir > 0 ? 0 : -0.014);
          put(alongX ? box(L, 0.035, 0.012, s, y, n, 0, 0, (dir * Math.PI) / 4) : box(0.012, 0.035, L, n, y, s, (-dir * Math.PI) / 4), P.trim);
        }
      }
    };
    skirt(-HX, WHX, -HZ + 0.07, true, -1); // the back, house and wing
    skirt(-HZ, 4.5, -HX + 0.07, false, -1); // the left end, house and porch
    skirt(-HX, -0.8, 4.43, true, 1); // the porch front, either side of the steps
    skirt(0.8, HX, 4.43, true, 1);
    skirt(HZ, 4.5, HX - 0.07, false, 1); // the porch's right end
    skirt(HX, WHX, HZ - 0.07, true, 1); // the wing's front
    skirt(-HZ, HZ, WHX - 0.07, false, 1); // the wing's right end
    put(box(2 * HX, 0.16, 4.5 - HZ, 0, F - 0.13, (HZ + 4.5) / 2), P.trim); // the porch's white rim
  } else {
    stoneBox(put, -3.58, 3.58, 0, F - 0.14, -2.78, 2.78, NX | PZ | NZ); // the wing's footing covers +x
    for (const x of [-3.38, -1.0, 1.0, 3.38]) {
      put(rbox(0.36, F - 0.24, 0.36, 0.04, x, (F - 0.24) / 2, 4.38), shade(0x8a847b, rnd, 0.1), K_STONE);
      put(rbox(0.4, 0.06, 0.4, 0.02, x, F - 0.21, 4.38), shade(0x9c958a, rnd, 0.1), K_STONE);
    }
    put(cyl(0.09, 0.09, 2 * HX, 0, F - 0.13, 4.38, 0, 0, Math.PI / 2), P.wall);
    put(box(2 * HX, 0.12, 4.38 - HZ, 0, F - 0.11, (HZ + 4.38) / 2), P.woodDark);
  }
  const boardW = (4.5 - HZ) / 8;
  const porchK = island ? K_PAINT : K_WOOD; // the island's porch is painted
  for (let i = 0; i < 8; i++) put(box(2 * HX, 0.05, boardW - 0.006, 0, F - 0.025, HZ + (i + 0.5) * boardW), shade(P.porch, rnd, 0.05), porchK);
  const stepD = 0.7 / 3;
  for (let i = 0; i < 3; i++) {
    const top = (F * (3 - i)) / 4, zc = 4.5 + (i + 0.5) * stepD;
    if (framed) put(box(1.6, top, stepD, 0, top / 2, zc), shade(P.porch, rnd, 0.04), porchK);
    else put(rbox(1.6 + (rnd() - 0.5) * 0.1, top, stepD + 0.02, 0.03, (rnd() - 0.5) * 0.05, top / 2, zc), shade(0x958e84, rnd, 0.12), K_STONE);
  }
  if (framed) for (const sx of [-0.83, 0.83]) put(box(0.05, 0.18, 0.9, sx, F / 2 - 0.02, 4.85, Math.atan2(F, 0.7)), island ? P.trim : P.porch);

  // posts
  for (const x of POST_X) {
    if (framed) put(box(0.12, POST_TOP - F, 0.12, x, (F + POST_TOP) / 2, POST_Z), P.trim);
    else put(cyl(0.085, 0.09, POST_TOP - F + 0.02, x, (F + POST_TOP) / 2, POST_Z), shade(P.wall, rnd, 0.06), K_LOG);
    if (island && !minimal) { // a plinth and a capital
      put(box(0.17, 0.14, 0.17, x, F + 0.07, POST_Z), P.trim);
      put(box(0.17, 0.06, 0.17, x, POST_TOP - 0.05, POST_Z), P.trim);
    }
  }

  /** A potted fern on the porch floor at x/z. */
  const fern = (x: number, z: number): void => {
    put(cyl(0.14, 0.1, 0.22, x, F + 0.11, z), 0xb5653d);
    put(cyl(0.155, 0.155, 0.035, x, F + 0.21, z), 0xc0714a);
    put(cyl(0.125, 0.125, 0.01, x, F + 0.225, z), 0x3b2a1e);
    const n = lo ? 6 : 11;
    for (let i = 0; i < n; i++) {
      const g = new THREE.ConeGeometry(0.055, 0.5, 4);
      g.scale(1, 1, 0.35);
      g.translate(0, 0.25, 0);
      g.rotateX(0.55 + rnd() * 0.5);
      g.rotateY((i / n) * Math.PI * 2 + rnd() * 0.3);
      g.translate(x, F + 0.22, z);
      put(g, shade(0x4f8a3e, rnd, 0.1), K_PLAIN);
    }
    put(sph(0.1, x, F + 0.27, z, 0.7), 0x4f8a3e);
  };
  /** The porch light: a wall sconce on the front wall at x, y. */
  const porchLight = (plx: number, ply: number): void => {
    const plz = IZ + NOUT;
    fput(box(0.12, 0.2, 0.025, plx, ply, plz + 0.0125), P.trim);
    fput(cyl(0.012, 0.012, 0.1, plx, ply, plz + 0.07, Math.PI / 2, 0, 0, 6), IRON);
    fput(cone(0.09, 0.07, plx, ply + 0.1, plz + 0.13), IRON);
    putter(front, bulbMat, 0)(sph(0.06, plx, ply + 0.02, plz + 0.13), 0xffffff);
  };

  if (florida) { // screens with kick plates
    const sput = putter(group, screenMat, 0);
    const run = (a: number, b: number, fixed: number, alongX: boolean): void => {
      const len = b - a, mid = (a + b) / 2;
      const part = (y: number, w: number, h: number, d: number, along = mid): void =>
        put(alongX ? box(w, h, d, along, y, fixed) : box(d, h, w, fixed, y, along), P.trim);
      part(F + 0.25, len, 0.5, 0.03);
      part(F + 0.52, len, 0.05, 0.08);
      part(POST_TOP - 0.03, len, 0.06, 0.08);
      if (len > 1.2) part((F + 0.55 + POST_TOP) / 2, 0.05, POST_TOP - F - 0.55, 0.06);
      const sh = POST_TOP - 0.06 - (F + 0.55);
      const g = new THREE.PlaneGeometry(len, sh);
      if (!alongX) g.rotateY(Math.PI / 2);
      g.translate(alongX ? mid : fixed, F + 0.55 + sh / 2, alongX ? fixed : mid);
      sput(g, 0xffffff);
    };
    run(-3.42, -1.0, POST_Z, true);
    run(1.0, 3.42, POST_Z, true);
    run(HZ + 0.02, POST_Z, -3.42, false);
    run(HZ + 0.02, POST_Z, 3.42, false);

    rockingChair(xform(-2.35, F, 3.55, 0.3), lo ? null : P.cushion);
    rockingChair(xform(2.35, F, 3.55, -0.3), lo ? null : 0x8fb07a);

    fern(-1.4, 4.15);
    fern(1.4, 4.15);
    porchLight(0.85, F + 1.72); // by the door
  } else if (island) {
    // white railings: a cap, top and bottom rails, square balusters
    const railing = (a: number, b: number, fixed: number, alongX: boolean): void => {
      const len = b - a - 0.12, mid = (a + b) / 2;
      const part = (y: number, w: number, h: number, d: number, along: number): void =>
        put(alongX ? box(w, h, d, along, y, fixed) : box(d, h, w, fixed, y, along), P.trim);
      part(F + 0.915, len, 0.035, 0.13, mid);
      part(F + 0.86, len, 0.07, 0.06, mid);
      part(F + 0.1, len, 0.06, 0.07, mid);
      const n = Math.max(2, Math.round(len / (lo ? 0.24 : 0.12)));
      for (let i = 0; i < n; i++) part(F + 0.475, 0.04, 0.7, 0.04, a + 0.06 + ((i + 0.5) * len) / n);
    };
    railing(-3.42, -1.0, POST_Z, true);
    railing(1.0, 3.42, POST_Z, true);
    railing(HZ + 0.02, POST_Z, -3.42, false);
    railing(HZ + 0.02, POST_Z, 3.42, false);

    porchLight(0, F + DOOR_H + 0.3); // over the door
    fern(-3.05, 3.0);

    /** An Adirondack chair at m (front +z): sloped seat slats on two stringers, a fanned slat back, wide arms. */
    const adirondack = (m: THREE.Matrix4, c: number): void => {
      const p = putter(group, vcMat, INK, m);
      const seatA = -0.32, ta = 0.35, ca = Math.cos(ta), sa = Math.sin(ta);
      for (const sx of [-1, 1]) {
        p(box(0.05, 0.1, 0.84, sx * 0.25, 0.22, -0.07, seatA), c); // a stringer, its back end on the floor
        p(box(0.05, 0.6, 0.07, sx * 0.3, 0.3, 0.24), c); // the front leg, up to the arm
        p(box(0.05, 0.36, 0.05, sx * 0.3, 0.42, -0.26), c); // the arm's back support
        p(box(0.14, 0.025, 0.7, sx * 0.32, 0.61, 0), c); // the arm
      }
      for (let i = 0; i < 5; i++) p(box(0.52, 0.022, 0.08, 0, 0.385 - i * 0.033, 0.25 - i * 0.1, seatA), c);
      for (let i = -2; i <= 2; i++) {
        const len = 0.82 - 0.05 * Math.abs(i) - 0.04 * i * i;
        p(box(0.085, len, 0.02, i * 0.1, 0.25 + (len / 2) * ca, -0.2 - (len / 2) * sa, -ta), c);
      }
      p(box(0.54, 0.05, 0.025, 0, 0.25 + 0.42 * ca, -0.22 - 0.42 * sa, -ta), c); // the back's crossbar
    };
    adirondack(xform(1.6, F, 3.7, 0.22), SHUTTER);
    adirondack(xform(2.8, F, 3.72, -0.22), ADIRONDACK);
    { // a little round side table between them, a conch on it
      const tx = 2.2, tz = 4.12;
      put(cyl(0.17, 0.17, 0.03, tx, F + 0.47, tz), P.trim);
      put(cyl(0.025, 0.025, 0.42, tx, F + 0.245, tz), P.trim);
      put(cyl(0.12, 0.13, 0.03, tx, F + 0.015, tz), P.trim);
      if (!lo) conch(put, tx - 0.03, F + 0.485, tz, 1.2, 0.9);
    }

    // a striped hammock across the porch's left bay, from a hook beside the door to the corner post
    {
      const ax = -0.9, az = IZ + NOUT + 0.03, bx = -3.36, bz = POST_Z - 0.06, hy = F + 1.5;
      const dx = bx - ax, dz = bz - az, half = Math.hypot(dx, dz) / 2;
      const hp = putter(front, vcMat, INK, xform((ax + bx) / 2, 0, (az + bz) / 2, Math.atan2(-dz, dx)));
      const sp = half - 0.55, sy = hy - 0.45, W = 0.58, sag = 0.42;
      for (const e of [-1, 1]) {
        hp(sph(0.03, e * half, hy, 0), IRON);
        hp(box(0.04, 0.035, W + 0.06, e * sp, sy, 0), P.woodLight); // the spreader bar
        for (const z of lo ? [0] : [-W / 2 + 0.02, -W / 6, W / 6, W / 2 - 0.02]) hp(rod(e * half, hy, 0, e * sp, sy + 0.01, z, 0.006, 3), ROPE, K_FABRIC);
      }
      // the bed: one strip per stripe, sagging along and dished across
      const stripes = [0xf3eee2, P.door, ADIRONDACK, SHUTTER, 0xf3eee2, P.door, ADIRONDACK];
      const sw = W / stripes.length, nu = lo ? 8 : 16, lf = 2 * sp;
      stripes.forEach((c, k) => {
        const g = new THREE.BoxGeometry(lf, 0.012, sw, nu, 1, 1);
        g.translate(0, sy - 0.01, -W / 2 + (k + 0.5) * sw);
        const pos = g.getAttribute("position");
        for (let i = 0; i < pos.count; i++) {
          const u = (2 * pos.getX(i)) / lf, v = (2 * pos.getZ(i)) / W, bow = 1 - u * u;
          pos.setY(i, pos.getY(i) - sag * bow - 0.07 * (1 - v * v) * bow);
        }
        g.computeVertexNormals();
        hp(g, c, K_FABRIC);
      });
      if (!lo) { // a pillow at the wall end
        const px = -sp + 0.32, u = px / sp;
        hp(rbox(0.26, 0.08, 0.36, 0.03, px, sy - 0.01 - (sag + 0.07) * (1 - u * u) + 0.05, 0), P.cushion);
      }
    }

    // string lights: sagging wires from post top to post top across the front, and back to the wall at each end
    {
      const yT = POST_TOP - 0.02, yW = POST_TOP + 0.24, wz = IZ + NOUT + 0.04;
      const spans: readonly (readonly [number, number, number, number, number, number])[] = [
        [-3.42, yT, POST_Z, -1.0, yT, POST_Z], [-1.0, yT, POST_Z, 1.0, yT, POST_Z], [1.0, yT, POST_Z, 3.42, yT, POST_Z],
        [-3.36, yW, wz, -3.42, yT, POST_Z - 0.06], [3.36, yW, wz, 3.42, yT, POST_Z - 0.06],
      ];
      const bulb = putter(group, bulbMat, 0);
      const segs = lo ? 4 : 8;
      for (const [x0, y0, z0, x1, y1, z1] of spans) {
        const len = Math.hypot(x1 - x0, z1 - z0), sag = 0.075 * len;
        const pt = (t: number): readonly [number, number, number] =>
          [x0 + (x1 - x0) * t, y0 + (y1 - y0) * t - 4 * sag * t * (1 - t), z0 + (z1 - z0) * t];
        for (let i = 0; i < segs; i++) {
          const [ax, ay, az] = pt(i / segs);
          const [bx, by, bz] = pt((i + 1) / segs);
          put(rod(ax, ay, az, bx, by, bz, 0.006, 3), IRON);
        }
        const nb = Math.max(2, Math.round(len / 0.32));
        for (let i = 0; i < nb; i++) {
          const [x, y, z] = pt((i + 0.5) / nb);
          if (!lo) put(cyl(0.012, 0.012, 0.03, x, y - 0.02, z, 0, 0, 0, 6), IRON);
          bulb(sph(0.032, x, y - 0.06, z, 1.25), 0xffffff);
          if (!lo) halos.push({ x, y: y - 0.06, z, s: 0.2 });
        }
      }
    }

    // a surfboard leaning on the front wall right of the door: a flattened ellipsoid, the nose pinched
    {
      const g = new THREE.SphereGeometry(1, lo ? 10 : 16, lo ? 8 : 12);
      const pos = g.getAttribute("position");
      for (let i = 0; i < pos.count; i++) {
        const t = pos.getY(i), nose = Math.max(0, t), tail = Math.max(0, -t);
        pos.setXYZ(i, pos.getX(i) * 0.26 * (1 - 0.5 * nose * nose) * (1 - 0.15 * tail * tail), t * 1.02, pos.getZ(i) * 0.035);
      }
      g.computeVertexNormals();
      const a = 0.13, bx = 0.89, zb = IZ + NOUT + 0.05 + 2.04 * Math.sin(a);
      const cy = F + 1.02 * Math.cos(a), cz = zb - 1.02 * Math.sin(a);
      fput(at(g, bx, cy, cz, -a), SURF);
      fput(box(0.014, 1.2, 0.004, bx, cy + 0.031 * Math.sin(a), cz + 0.031 * Math.cos(a), -a), P.trim, K_PLAIN); // the stringer
    }
  } else { // split rails
    const rail = (a: number, b: number, fixed: number, alongX: boolean, y: number): void => {
      const g = new THREE.CylinderGeometry(0.06, 0.06, b - a + 0.1, 3);
      g.rotateY(rnd() * 2);
      if (alongX) g.rotateZ(Math.PI / 2);
      else g.rotateX(Math.PI / 2);
      g.translate(alongX ? (a + b) / 2 : fixed, y, alongX ? fixed : (a + b) / 2);
      put(g, shade(0x8a6a4a, rnd, 0.08), K_LOG);
    };
    for (const y of [F + 0.38, F + 0.75]) {
      rail(-3.42, -1.0, POST_Z, true, y);
      rail(1.0, 3.42, POST_Z, true, y);
      rail(2.97, POST_Z, -3.42, false, y);
      rail(2.97, POST_Z, 3.42, false, y);
    }
    rockingChair(xform(-2.3, F, 3.55, 0.3), lo ? null : P.cushion);

    // lantern hung from a bracket on the post by the steps
    const lx = 1.0, lz = POST_Z - 0.3, ly = F + 1.38;
    put(box(0.04, 0.04, 0.34, lx, F + 1.66, POST_Z - 0.17), IRON);
    put(cyl(0.004, 0.004, 0.12, lx, F + 1.58, lz, 0, 0, 0, 4), IRON);
    put(cone(0.075, 0.07, lx, ly + 0.13, lz), IRON);
    put(cyl(0.06, 0.065, 0.025, lx, ly - 0.06, lz), IRON);
    if (!lo) for (const cx of [-0.045, 0.045]) for (const cz of [-0.045, 0.045]) put(box(0.01, 0.15, 0.01, lx + cx, ly + 0.02, lz + cz), IRON);
    putter(group, bulbMat, 0)(cyl(0.042, 0.042, 0.13, lx, ly + 0.02, lz), 0xffffff);

    if (!lo) { // firewood stacked against the front wall, right of the door
      for (let row = 0; row < 3; row++) {
        for (let i = 0; i < 3 - row; i++) {
          put(cyl(0.07, 0.07, 1.4, 2.3, F + 0.07 + row * 0.12, 2.86 + i * 0.14 + row * 0.07, 0, 0, Math.PI / 2), shade(0x5a3a24, rnd, 0.12), K_LOG);
        }
      }
    }
    if (hi) { // a wash bucket
      put(cyl(0.12, 0.1, 0.22, -1.4, F + 0.11, 4.1), 0x8a6a4a);
      for (const y of [0.05, 0.17]) put(cyl(0.123, 0.123, 0.015, -1.4, F + y, 4.1), IRON);
    }
  }

  // ── main roof (cut away) ───────────────────────────────────────────────────
  interface Slope { zr: number; yr: number; a: number; dir: number }
  const onSlope = (g: THREE.BufferGeometry, u: number, s: number, h: number, sl: Slope, tilt = 0): THREE.BufferGeometry => {
    const sa = Math.sin(sl.a), ca = Math.cos(sl.a);
    return at(g, u, sl.yr - s * sa + h * ca, sl.zr + sl.dir * (s * ca + h * sa), sl.dir * (sl.a - tilt));
  };
  /** A roof slope's skin, 2 hx wide around x = cx: tin with ribs (Florida), painted standing seam (island) or cedar
   *  shakes (Ozarks). */
  const roofSkin = (parent: THREE.Object3D, sl: Slope, L: number, hx: number, th: number, cx = 0): void => {
    const p = putter(parent, vcMat, INK, cx ? xform(cx, 0, 0) : undefined);
    if (island) {
      p(onSlope(new THREE.BoxGeometry(2 * hx, th, L), 0, L / 2, -th / 2, sl), P.roof, K_SEAM);
      // the seams stand on the shader's pan lines (every 0.45 in cabin x), so the wing's and the porch's line up
      const step = lo ? 0.9 : 0.45;
      for (let x = Math.ceil((cx - hx + 0.1) / step) * step; x < cx + hx - 0.08; x += step) {
        p(onSlope(new THREE.BoxGeometry(0.024, 0.045, L), x - cx, L / 2, 0.0225, sl), P.roof, K_SEAM);
      }
    } else if (florida) {
      p(onSlope(new THREE.BoxGeometry(2 * hx, th, L), 0, L / 2, -th / 2, sl), P.roof, K_TIN);
      const step = lo ? 0.9 : 0.45;
      for (let u = -hx + 0.2; u < hx - 0.1; u += step) p(onSlope(new THREE.BoxGeometry(0.035, 0.05, L), u, L / 2, 0.02, sl), P.roof, K_TIN);
    } else {
      p(onSlope(new THREE.BoxGeometry(2 * hx, th, L), 0, L / 2, -th / 2, sl), P.roofDark);
      // cedar shakes, eave course first; each course tilted so its butt stands proud of the one below
      for (let c = 0; ; c++) {
        const sc = L - c * 0.27;
        if (sc - 0.38 < -0.06) break;
        if (lo) {
          p(onSlope(new THREE.BoxGeometry(2 * hx, 0.035, 0.38), 0, sc - 0.19, 0.03, sl, 0.1), c % 2 ? P.roof : P.roofDark);
          continue;
        }
        let u = -hx - rnd() * 0.15;
        while (u < hx) {
          const w = Math.min(0.18 + rnd() * 0.14, hx - u);
          if (w > 0.04) p(onSlope(new THREE.BoxGeometry(w - 0.015, 0.035, 0.38), u + w / 2, sc - 0.19, 0.03, sl, 0.1), shade(rnd() < 0.5 ? P.roof : P.roofDark, rnd, 0.08), K_SHAKE);
          u += w;
        }
      }
    }
  };
  const trimC = framed ? P.trim : P.woodDark;
  for (const dir of [1, -1]) {
    const sl: Slope = { zr: 0, yr: ROOF_TOP, a: ROOF_A, dir };
    roofSkin(roof, sl, ROOF_L, ROOF_HX, ROOF_TH);
    for (const side of [-1, 1]) rput(onSlope(new THREE.BoxGeometry(0.07, 0.2, ROOF_L + 0.02), side * (ROOF_HX + 0.035), ROOF_L / 2, -0.06, sl), trimC);
    rput(onSlope(new THREE.BoxGeometry(2 * ROOF_HX + 0.14, 0.18, 0.05), 0, ROOF_L - 0.025, -0.07, sl), trimC);
  }
  if (island) rput(box(2 * ROOF_HX + 0.04, 0.06, 0.3, 0, ROOF_TOP + 0.02, 0), P.roofDark, K_SEAM);
  else if (florida) rput(box(2 * ROOF_HX + 0.04, 0.05, 0.36, 0, ROOF_TOP + 0.01, 0), P.roofDark, K_TIN);
  else rput(box(2 * ROOF_HX + 0.04, 0.1, 0.24, 0, ROOF_TOP + 0.03, 0), P.woodDark);
  /** The island's gable end with its outer face at x (eaves at wt, apex at ry): clapboard laps on the shader's board
   *  lines, and when `vy` is set a louvered vent centered there (the laps stop short of it). */
  const gableEnd = (x: number, wt: number, ry: number, vy: number | null): void => {
    const s = Math.sign(x), step = lo ? 0.36 : 0.18;
    for (let y = Math.ceil((wt + 0.01) / step) * step; y < ry - 0.15; y += step) {
      const hz = (HZ * (ry - y - 0.03)) / (ry - wt) - 0.05, yy = y + 0.015;
      if (hz < 0.1) continue;
      if (vy === null || Math.abs(yy - vy) > 0.24) rput(box(0.022, 0.03, 2 * hz, x + s * 0.011, yy, 0), P.batten);
      else if (hz > 0.4) for (const e of [-1, 1]) rput(box(0.022, 0.03, hz - 0.29, x + s * 0.011, yy, (e * (hz + 0.29)) / 2), P.batten);
    }
    if (vy === null) return;
    const xo = x + s * 0.02;
    rput(box(0.012, 0.38, 0.44, x + s * 0.006, vy, 0), SHUTTER_DARK);
    for (const e of [-1, 1]) {
      rput(box(0.04, 0.05, 0.54, xo, vy + e * 0.215, 0), P.trim);
      rput(box(0.04, 0.38, 0.05, xo, vy, e * 0.245), P.trim);
    }
    for (let i = 0; i < 5; i++) rput(box(0.035, 0.012, 0.44, xo, vy - 0.14 + i * 0.07, 0, 0, 0, -s * 0.6), P.trim);
  };
  // gables
  {
    const tri = new THREE.Shape();
    tri.moveTo(-HZ, WT);
    tri.lineTo(HZ, WT);
    tri.lineTo(0, RY);
    tri.closePath();
    const gc = framed ? P.wall : 0x7a5a3a, bc = florida ? P.batten : 0x5e4430;
    for (const side of [-1, 1]) {
      const g = new THREE.ExtrudeGeometry(tri, { depth: 0.2, bevelEnabled: false });
      g.rotateY(-Math.PI / 2);
      g.translate(side > 0 ? HX : -IX, 0, 0);
      rput(g, gc);
      if (island) { // the vent on the open left gable; the wing's roof meets the right one
        gableEnd(side * HX, WT, RY, side < 0 ? RY - 0.8 : null);
        continue;
      }
      for (let z = -HZ + 0.2; z < HZ - 0.15; z += lo ? 0.72 : 0.36) {
        const h = RY - (Math.abs(z) * (RY - WT)) / HZ - WT - 0.06;
        if (h < 0.1) continue;
        rput(box(0.025, h, 0.05, side * (HX + 0.0125), WT + h / 2, z), bc);
      }
    }
  }

  // ── porch roof (cut away) ──────────────────────────────────────────────────
  {
    const sl: Slope = { zr: HZ, yr: PR_Y0, a: PR_A, dir: 1 };
    roofSkin(porchRoof, sl, PR_L, PR_HX, PR_TH);
    if (framed) {
      pput(onSlope(new THREE.BoxGeometry(2 * PR_HX - 0.1, 0.02, PR_L - 0.12), 0, PR_L / 2, -PR_TH - 0.012, sl), 0x9ccfd3); // haint-blue ceiling
      pput(box(2 * PR_HX - 0.2, 0.14, 0.14, 0, POST_TOP + 0.07, POST_Z), P.trim);
    } else {
      pput(cyl(0.09, 0.09, 2 * PR_HX - 0.1, 0, POST_TOP + 0.07, POST_Z, 0, 0, Math.PI / 2), P.wall);
    }
    pput(onSlope(new THREE.BoxGeometry(2 * PR_HX + 0.1, 0.16, 0.05), 0, PR_L - 0.025, -0.06, sl), trimC);
  }

  // ── the workshop wing (its front wall and roof cut away) ───────────────────
  const stations: { id: KgwStationId; obj: THREE.Object3D; stand: THREE.Vector3; face: number }[] = [];
  const frames: { id: KgwStationId; plane: THREE.Mesh; aspect: number; px: { w: number; h: number } }[] = [];
  /** A station's group at its focal point; the avatar uses it standing at (sx, sz), turned to `face`. */
  const station = (id: KgwStationId, x: number, y: number, z: number, sx: number, sz: number, face: number): THREE.Group => {
    const g = new THREE.Group();
    g.name = `kgw-station-${id}`;
    g.position.set(x, y, z);
    group.add(g);
    stations.push({ id, obj: g, stand: new THREE.Vector3(sx, F, sz), face });
    return g;
  };
  const pickGeo = new THREE.BoxGeometry(1, 1, 1);
  geos.push(pickGeo);
  /** An invisible box (station-local) that takes the clicks for a table whose parts stay merged with the room's; a
   *  little larger than the parts and their ink, so a ray meets it first (the scene stops at the first opaque hit). */
  const pickBox = (parent: THREE.Object3D, w: number, h: number, d: number, x: number, y: number, z: number): void => {
    const m = new THREE.Mesh(pickGeo, surfMat);
    m.scale.set(w + 0.08, h + 0.08, d + 0.08);
    m.position.set(x, y, z);
    parent.add(m);
  };
  const WIN0 = -NIN; // how far a wall's inner surface stands into the room (the Ozarks logs bulge)
  const LOOM_GAIN = 1.7; // the threads glow past white so the bloom picks them up
  const loomMat = basic({ color: new THREE.Color("#7fd8ff").multiplyScalar(LOOM_GAIN), vertexColors: true });
  // P-WORLDS.KG10 (ADR-0715): the rod rack's mount, its footprint, headroom and wall (set in the wing's build below)
  const rackMount = new THREE.Group();
  rackMount.name = "kgw-rack";
  let rackFoot: KgwBox = { minX: WX1, maxX: WX1, minZ: IZ, maxZ: IZ };
  let rackHead = (_lz: number): number => 0;
  let rackLight: THREE.PointLight | null = null; // P-WORLDS.KG11: the full tier's lamp over the rack
  const bellPivot = new THREE.Group();
  bellPivot.name = "kgw-bell-pivot";
  const clapPivot = new THREE.Group();
  clapPivot.name = "kgw-bell-clapper";
  {
    // floor and footing
    put(box(WHX - HX, 0.2, 2 * HZ, (HX + WHX) / 2, F - 0.1, 0), P.floor);
    if (floorMat) {
      const g = at(new THREE.PlaneGeometry(WX1 - HX, 2 * IZ), WCX, F + 0.004, 0, -Math.PI / 2);
      // the plank texture spans the main room's 2 IX: scale u so the boards keep their length
      const uv = g.getAttribute("uv");
      for (let i = 0; i < uv.count; i++) uv.setX(i, uv.getX(i) * ((WX1 - HX) / (2 * IX)));
      putter(group, floorMat, 0)(g, 0xffffff);
    }
    surface("floor", WX1 - HX, 2 * IZ, group, WCX, F, 0);
    if (hi) rug(0.75, 0.42, CRAFT_X, 1.75);
    if (florida) {
      for (const x of [WCX + 0.1, WHX - 0.2]) for (const z of [-2.5, 0, 2.5]) put(box(0.26, F - 0.2, 0.26, x, (F - 0.2) / 2, z), shade(0x9a5a45, rnd, 0.08), K_STONE);
    } else if (!island) { // (the island's pilings and lattice already run under the wing)
      stoneBox(put, 3.58, WHX + 0.08, 0, F - 0.14, -2.78, 2.78, PX | PZ | NZ);
    }

    // walls: the front one cuts away; Ozarks log ends run on from the main walls' and cross past the far corners
    const wf = mkWall(front, 0, IZ, 0, false, true, [winHole(WCX)]);
    const wb = mkWall(group, 0, -IZ, Math.PI, false, false, []);
    const wr = mkWall(group, WX1, 0, Math.PI / 2, true, false, [winHole(-1.3)]);
    shell(wf, HX, WX1, HX, WHX, WTW, HX + 0.25, WHX + 0.25);
    shell(wb, -WX1, -HX, -WHX, -HX, WTW, -WHX - 0.25, -HX - 0.25);
    shell(wr, -IZ, IZ, -IZ, IZ, WTW, -2.95, 2.95);
    windowAt(wf, WCX);
    windowAt(wr, -1.3);
    if (framed) for (const sz of [-1, 1]) (sz > 0 ? fput : put)(box(0.17, WTW - F + 0.18, 0.17, WHX - 0.06, (WTW + F - 0.18) / 2, sz * (HZ - 0.06)), P.trim);

    // roof: a flatter gable along x, its inner end under the main roof's overhang; the front slope starts past the
    // porch roof's end (which runs on 0.12 beyond the main wall), and a filler closes the wall up to the main eave there
    for (const dir of [1, -1]) {
      const x0 = dir > 0 ? PR_HX + 0.02 : WROOF_X0, whx = (WROOF_X1 - x0) / 2, wcx = (x0 + WROOF_X1) / 2;
      const sl: Slope = { zr: 0, yr: WROOF_TOP, a: WROOF_A, dir };
      roofSkin(roof, sl, WROOF_L, whx, ROOF_TH, wcx);
      rput(onSlope(new THREE.BoxGeometry(0.07, 0.2, WROOF_L + 0.02), WROOF_X1 + 0.035, WROOF_L / 2, -0.06, sl), trimC);
      rput(onSlope(new THREE.BoxGeometry(2 * whx + 0.07, 0.18, 0.05), wcx + 0.035, WROOF_L - 0.025, -0.07, sl), trimC);
    }
    fput(box(PR_HX + 0.02 - HX, WT - WTW, 0.2, (HX + PR_HX + 0.02) / 2, (WT + WTW) / 2, IZ + 0.1), framed ? P.wall : 0x7a5a3a);
    const rhx = (WROOF_X1 - WROOF_X0) / 2, rcx = (WROOF_X0 + WROOF_X1) / 2;
    if (island) rput(box(2 * rhx + 0.04, 0.06, 0.3, rcx, WROOF_TOP + 0.02, 0), P.roofDark, K_SEAM);
    else if (florida) rput(box(2 * rhx + 0.04, 0.05, 0.36, rcx, WROOF_TOP + 0.01, 0), P.roofDark, K_TIN);
    else rput(box(2 * rhx + 0.04, 0.1, 0.24, rcx, WROOF_TOP + 0.03, 0), P.woodDark);
    {
      const tri = new THREE.Shape();
      tri.moveTo(-HZ, WTW);
      tri.lineTo(HZ, WTW);
      tri.lineTo(0, WRY);
      tri.closePath();
      const g = new THREE.ExtrudeGeometry(tri, { depth: 0.2, bevelEnabled: false });
      g.rotateY(-Math.PI / 2);
      g.translate(WHX, 0, 0);
      rput(g, framed ? P.wall : 0x7a5a3a);
      if (island) gableEnd(WHX, WTW, WRY, WRY - 0.6);
      else {
        for (let z = -HZ + 0.2; z < HZ - 0.15; z += lo ? 0.72 : 0.36) {
          const h = WRY - (Math.abs(z) * (WRY - WTW)) / HZ - WTW - 0.06;
          if (h < 0.1) continue;
          rput(box(0.025, h, 0.05, WHX + 0.0125, WTW + h / 2, z), florida ? P.batten : 0x5e4430);
        }
      }
    }

    // ── the workbench against the back wall: a thick top, a bench vise, an anvil, a pegboard of tools ──
    const bz0 = -IZ + WIN0 + 0.02, bz1 = bz0 + 0.7, bzc = (bz0 + bz1) / 2, bx0 = BENCH_X - 1.0, bx1 = BENCH_X + 1.0;
    const legH = BENCH_Y - 0.1 - F;
    const strips = lo ? 1 : 5, sd = 0.7 / strips;
    for (let i = 0; i < strips; i++) put(box(2.0, 0.1, sd - 0.004, BENCH_X, BENCH_Y - 0.05, bz0 + (i + 0.5) * sd), shade(P.woodLight, rnd, 0.06), K_WOOD);
    for (const lx of [bx0 + 0.1, bx1 - 0.1]) for (const lz of [bz0 + 0.1, bz1 - 0.1]) put(box(0.11, legH, 0.11, lx, F + legH / 2, lz), P.wood);
    put(box(1.8, 0.1, 0.03, BENCH_X, BENCH_Y - 0.15, bz1 - 0.07), P.wood); // apron
    put(box(1.8, 0.04, 0.56, BENCH_X, F + 0.2, bzc), P.wood); // the shelf below
    if (!lo) {
      put(rbox(0.45, 0.22, 0.38, 0.015, BENCH_X - 0.45, F + 0.33, bzc), P.woodDark); // a box of offcuts
      for (let i = 0; i < 3; i++) put(box(0.75, 0.04, 0.12, BENCH_X + 0.4, F + 0.24 + i * 0.045, bzc - 0.1 + i * 0.07), shade(P.woodLight, rnd, 0.08), K_WOOD);
    }
    const vx = bx0 + 0.25; // the vise, on the top at the front left corner
    put(box(0.16, 0.04, 0.16, vx, BENCH_Y + 0.02, bz1 - 0.1), IRON);
    put(box(0.1, 0.09, 0.22, vx, BENCH_Y + 0.085, bz1 - 0.08), 0x3a3a40);
    for (const jz of [bz1 - 0.17, bz1 + 0.01]) put(box(0.17, 0.07, 0.03, vx, BENCH_Y + 0.15, jz), IRON);
    put(cyl(0.012, 0.012, 0.18, vx, BENCH_Y + 0.08, bz1 + 0.08, Math.PI / 2), IRON);
    put(cyl(0.008, 0.008, 0.2, vx, BENCH_Y + 0.08, bz1 + 0.16, 0, 0, Math.PI / 2), IRON);
    for (const s of [-1, 1]) put(sph(0.016, vx + s * 0.1, BENCH_Y + 0.08, bz1 + 0.16), IRON);
    const ax = bx1 - 0.3, az = bzc; // the anvil, at the right end
    put(box(0.2, 0.06, 0.14, ax, BENCH_Y + 0.03, az), IRON);
    put(box(0.1, 0.07, 0.08, ax, BENCH_Y + 0.095, az), IRON);
    put(box(0.28, 0.06, 0.12, ax, BENCH_Y + 0.16, az), 0x55555c);
    put(at(new THREE.ConeGeometry(0.05, 0.14, SEG), ax - 0.21, BENCH_Y + 0.165, az, 0, 0, Math.PI / 2), 0x55555c); // the horn
    // the pegboard and its tools
    const pz = -IZ + WIN0 + 0.012, py = F + 1.55, tz = pz + 0.03;
    put(box(1.6, 0.8, 0.024, BENCH_X, py, pz), P.woodLight);
    if (hi) for (let i = 0; i < 15; i++) for (let j = 0; j < 7; j++) put(box(0.014, 0.014, 0.004, BENCH_X - 0.7 + i * 0.1, py - 0.3 + j * 0.1, pz + 0.013), P.woodDark);
    const peg = (x: number, y: number): void => put(cyl(0.008, 0.008, 0.06, x, y, pz + 0.04, Math.PI / 2, 0, 0, 6), P.woodDark);
    peg(BENCH_X - 0.6, py + 0.2);
    put(box(0.03, 0.3, 0.025, BENCH_X - 0.6, py - 0.02, tz), P.wood); // hammer
    put(box(0.13, 0.045, 0.04, BENCH_X - 0.6, py + 0.15, tz), IRON);
    peg(BENCH_X - 0.15, py + 0.27);
    put(box(0.42, 0.11, 0.006, BENCH_X - 0.2, py + 0.18, tz), 0x55555c); // saw
    put(box(0.1, 0.12, 0.022, BENCH_X + 0.06, py + 0.2, tz), P.wood);
    peg(BENCH_X + 0.62, py + 0.16);
    put(at(new THREE.TorusGeometry(0.1, 0.022, 5, lo ? 10 : 16), BENCH_X + 0.62, py + 0.05, tz), 0xd8c27a); // a coil of rope
    if (!lo) {
      peg(BENCH_X + 0.3, py + 0.12);
      put(box(0.026, 0.26, 0.01, BENCH_X + 0.3, py - 0.04, tz), 0x55555c); // wrench
      put(at(new THREE.TorusGeometry(0.03, 0.01, 4, 10), BENCH_X + 0.3, py + 0.1, tz), 0x55555c);
      for (const [x, c] of [[BENCH_X - 0.25, P.cushion], [BENCH_X - 0.12, P.curtain]] as const) { // screwdrivers
        peg(x, py - 0.08);
        put(cyl(0.016, 0.016, 0.1, x, py - 0.15, tz), c);
        put(cyl(0.005, 0.005, 0.12, x, py - 0.26, tz), IRON);
      }
    }
    const benchG = station("bench", BENCH_X, BENCH_Y, bzc, BENCH_X, -1.2, Math.PI);
    pickBox(benchG, 2.0, BENCH_Y - F, 0.7, 0, -(BENCH_Y - F) / 2, 0);
    pickBox(benchG, 0.42, 0.22, 0.16, ax - 0.07 - BENCH_X, 0.11, az - bzc); // the anvil, horn to heel
    pickBox(benchG, 0.22, 0.2, 0.42, vx - BENCH_X, 0.1, bz1 + 0.04 - bzc);
    surface("bench", ax - 0.35 - (bx0 + 0.4), 0.5, group, (ax - 0.35 + bx0 + 0.4) / 2, BENCH_Y, bzc);

    // ── the crafting table and its idea loom: threads and a few glowing nodes in the user's hue ──
    const tx0 = CRAFT_X - 0.7, tx1 = CRAFT_X + 0.7;
    put(rbox(1.4, 0.07, 0.8, 0.015, CRAFT_X, CRAFT_Y - 0.035, CRAFT_Z), P.woodLight);
    const tLeg = CRAFT_Y - 0.07 - F;
    for (const lx of [tx0 + 0.1, tx1 - 0.1]) for (const lz of [-0.32, 0.32]) put(box(0.09, tLeg, 0.09, lx, F + tLeg / 2, CRAFT_Z + lz), P.wood);
    for (const lz of [-0.32, 0.32]) put(box(1.12, 0.09, 0.03, CRAFT_X, CRAFT_Y - 0.115, CRAFT_Z + lz), P.wood);
    for (const lx of [tx0 + 0.1, tx1 - 0.1]) put(box(0.03, 0.09, 0.55, lx, CRAFT_Y - 0.115, CRAFT_Z), P.wood);
    put(box(1.12, 0.05, 0.05, CRAFT_X, F + 0.15, CRAFT_Z), P.wood);
    const lz = CRAFT_Z - 0.22; // the loom stands across the table's back half
    for (const s of [-1, 1]) {
      put(box(0.05, 0.66, 0.05, CRAFT_X + s * 0.58, CRAFT_Y + 0.33, lz), P.wood);
      put(box(0.06, 0.04, 0.24, CRAFT_X + s * 0.58, CRAFT_Y + 0.02, lz), P.woodDark);
    }
    for (const y of [0.08, 0.64]) put(cyl(0.025, 0.025, 1.24, CRAFT_X, CRAFT_Y + y, lz, 0, 0, Math.PI / 2), P.woodDark);
    if (!lo) for (const [sx, sz, c] of [[0.64, -0.05, 0xc0584a], [-0.64, -0.08, 0x3f6e8c], [0.64, 0.06, 0xd9a441]] as const) {
      put(cyl(0.032, 0.032, 0.07, CRAFT_X + sx, CRAFT_Y + 0.035, CRAFT_Z + sz), c, K_FABRIC); // spools of yarn
    }
    const craftG = station("craft", CRAFT_X, CRAFT_Y, CRAFT_Z, CRAFT_X, CRAFT_Z + 0.95, Math.PI);
    const loom = putter(craftG, loomMat, 0);
    const lzl = lz - CRAFT_Z, warps = lo ? 7 : 13;
    for (let i = 0; i < warps; i++) loom(box(0.006, 0.54, 0.006, -0.5 + i / (warps - 1), 0.36, lzl), 0x8c8c8c, K_PLAIN);
    for (let j = 0; j < (lo ? 2 : 4); j++) loom(box(1.02, 0.007, 0.008, 0, 0.13 + j * 0.035, lzl), 0xb4b4b4, K_PLAIN);
    const nodes: readonly (readonly [number, number])[] = [[-0.32, 0.46], [-0.05, 0.3], [0.24, 0.5], [0.38, 0.24], [-0.36, 0.22], [0.08, 0.56]];
    const links: readonly (readonly [number, number])[] = [[0, 1], [1, 2], [1, 3], [4, 1], [2, 5], [0, 5]];
    for (const [a, b] of links) {
      const pa = nodes[a], pb = nodes[b];
      if (!pa || !pb) continue;
      const dx = pb[0] - pa[0], dy = pb[1] - pa[1];
      loom(at(new THREE.CylinderGeometry(0.005, 0.005, Math.hypot(dx, dy), 4), (pa[0] + pb[0]) / 2, (pa[1] + pb[1]) / 2, lzl + 0.008, 0, 0, Math.atan2(dy, dx) - Math.PI / 2), 0xd2d2d2, K_PLAIN);
    }
    for (const [x, y] of nodes) loom(sph(0.024, x, y, lzl + 0.01), 0xffffff, K_PLAIN);
    pickBox(craftG, 1.4, CRAFT_Y - F, 0.8, 0, -(CRAFT_Y - F) / 2, 0);
    pickBox(craftG, 1.24, 0.68, 0.12, 0, 0.34, lzl);
    surface("table", 1.2, 0.34, group, CRAFT_X, CRAFT_Y, CRAFT_Z + 0.2); // the edge in front of the loom

    // ── P-WORLDS.KG10 (ADR-0715): the rod rack on the wing's front wall, right of its window ──
    // P-WORLDS.KG11 (ADR-0716): its loading side faces the front wall (which cuts away for the Cabin's camera above
    // the front), so from that camera the rods show their reels and lean away from it, back toward the ridge where
    // the roof is highest; the avatar uses it from the room side. Unturned: a rack-local point (lx, ly, lz) lands at
    // world (x0 + lx, ly, z0 + lz). Its footprint comes from the geometry.
    {
      const rg = rackGeometry(o.tier);
      geos.push(rg);
      rg.computeBoundingBox();
      const bb = rg.boundingBox ?? new THREE.Box3(new THREE.Vector3(-0.65, 0, -0.225), new THREE.Vector3(0.65, 1.6, 0.225));
      rg.setAttribute("aSurf", new THREE.BufferAttribute(new Float32Array(rg.getAttribute("position").count).fill(K_WOOD + 0.25), 1));
      const wallZ = IZ - WIN0 - 0.03;
      const x0 = WX1 - WIN0 - RACK_X1 - bb.max.x, z0 = wallZ - 0.05 - bb.max.z;
      const xA = x0 + bb.min.x, xB = x0 + bb.max.x, backZ = z0 + bb.min.z, faceZ = z0 + bb.max.z;
      const lift = Math.max(0, -bb.min.y), h = bb.max.y + lift;
      const fx = (xA + xB) / 2, fz = (backZ + faceZ) / 2, fy = F + Math.min(1.0, h * 0.55); // the focal point
      const rackG = station("rack", fx, fy, fz, fx, backZ - 0.45, 0);
      rackMount.position.set(x0 - fx, F + lift - fy, z0 - fz);
      rackG.add(rackMount);
      const rm = new THREE.Mesh(rg, vcMat);
      rm.name = "kgw-rack-frame";
      rackMount.add(rm);
      kit.outline(rm, INK);
      pickBox(rackG, xB - xA, h, faceZ - backZ, 0, F + h / 2 - fy, 0);
      rackFoot = { minX: xA - 0.04, maxX: Math.min(WX1, xB + 0.04), minZ: backZ - 0.04, maxZ: IZ };
      // the wing roof's underside over a rack-local z (it slopes down from the ridge at z 0 to the wall tops)
      rackHead = (lz: number): number => WRY - ((WRY - WTW) * Math.abs(z0 + lz)) / HZ - 0.06 - (F + lift);
      // P-WORLDS.KG11: on the full tier a small warm lamp hanging on the room side of the rack (clear of the leaning
      // rods), so they are not in shadow from above
      if (o.tier === "full") {
        const lz = backZ - 0.55, ly = F + 2.3, top = WRY - ((WRY - WTW) * Math.abs(lz)) / HZ - 0.02;
        rackLight = new THREE.PointLight(0xffc27a, 0.9, 3.0, 2);
        rackLight.position.set(fx, ly - 0.05, lz);
        group.add(rackLight);
        putter(group, bulbMat, 0)(cyl(0.035, 0.035, 0.06, fx, ly, lz), 0xffffff);
        put(cone(0.07, 0.06, fx, ly + 0.05, lz), IRON); // its little shade
        put(cyl(0.004, 0.004, top - ly - 0.08, fx, (top + ly + 0.08) / 2, lz, 0, 0, 0, 4), IRON);
      }
    }

    // ── a crate of odds and ends under the right wall's window ──
    put(rbox(0.5, 0.42, 0.45, 0.02, CRATE_X - WIN0, F + 0.21, CRATE_Z), P.wood);
    for (const y of [0.1, 0.32]) put(box(0.52, 0.05, 0.47, CRATE_X - WIN0, F + y, CRATE_Z), P.woodDark);

    // ── the brass bell on a bracket, the wing's right wall ──
    const wx = WX1 - WIN0, hx = wx - 0.3;
    put(box(0.03, 0.26, 0.1, wx - 0.015, BELL_Y - 0.05, BELL_Z), IRON);
    put(box(0.34, 0.03, 0.03, wx - 0.17, BELL_Y + 0.03, BELL_Z), IRON);
    put(box(0.02, 0.26, 0.02, wx - 0.1, BELL_Y - 0.065, BELL_Z, 0, 0, 0.87), IRON); // the brace
    put(sph(0.02, wx - 0.33, BELL_Y + 0.03, BELL_Z), IRON);
    const bellG = station("bell", hx, BELL_Y - 0.17, BELL_Z, WX1 - 0.65, BELL_Z, Math.PI / 2);
    bellPivot.position.set(0, 0.17, 0);
    bellG.add(bellPivot);
    clapPivot.position.set(0, -0.08, 0);
    bellPivot.add(clapPivot);
    const bp = putter(bellPivot, vcMat, INK), cp = putter(clapPivot, vcMat, INK);
    bp(box(0.03, 0.05, 0.05, 0, -0.01, 0), IRON); // the shackle
    bp(cyl(0.02, 0.026, 0.04, 0, -0.035, 0), BRASS);
    // the bell's wall, inner surface down to the lip then the outer back up (LatheGeometry faces out on an upward run)
    const prof: readonly (readonly [number, number])[] = [[0, -0.08], [0.055, -0.085], [0.072, -0.12], [0.083, -0.2], [0.11, -0.282],
      [0.128, -0.3], [0.137, -0.29], [0.118, -0.262], [0.095, -0.2], [0.085, -0.12], [0.075, -0.075], [0.05, -0.05], [0, -0.05]];
    bp(new THREE.LatheGeometry(prof.map(([r, y]) => new THREE.Vector2(r, y)), lo ? 10 : 18), BRASS, K_METAL);
    cp(cyl(0.006, 0.006, 0.16, 0, -0.08, 0, 0, 0, 0, 6), IRON);
    cp(sph(0.026, 0, -0.17, 0), IRON);
    cp(box(0.014, 0.16, 0.014, 0, -0.27, 0), 0xe9dcc0); // the lanyard
    cp(sph(0.018, 0, -0.35, 0), 0xe9dcc0);

    // ── the frames: one over the chest, two on the wall the wing shares with the main room, one on its right wall ──
    const frame = (id: KgwStationId, x: number, y: number, z: number, yaw: number, w: number, h: number, px: { w: number; h: number }, mc: number, sx: number, sz: number): void => {
      const digital = id === "digital";
      const g = station(id, x, y, z, sx, sz, Math.atan2(-Math.sin(yaw), -Math.cos(yaw)));
      g.rotation.y = yaw;
      const fp = putter(group, vcMat, INK, xform(x, y, z, yaw));
      const mw = digital ? 0.028 : 0.05, md = digital ? 0.024 : 0.04;
      fp(box(w + 2 * mw, mw, md, 0, h / 2 + mw / 2, md / 2), mc);
      fp(box(w + 2 * mw, mw, md, 0, -h / 2 - mw / 2, md / 2), mc);
      fp(box(mw, h, md, -w / 2 - mw / 2, 0, md / 2), mc);
      fp(box(mw, h, md, w / 2 + mw / 2, 0, md / 2), mc);
      fp(box(w, h, 0.01, 0, 0, 0.005), digital ? 0x1c1c20 : P.woodDark); // the backing
      const pg = new THREE.PlaneGeometry(w, h);
      geos.push(pg);
      const plane = new THREE.Mesh(pg, new THREE.MeshBasicMaterial({ color: CANVAS }));
      mats.push(plane.material);
      plane.name = `kgw-frame-${id}`;
      plane.position.z = digital ? 0.014 : 0.02;
      g.add(plane);
      frames.push({ id, plane, aspect: w / h, px });
    };
    frame("frame-1", CHEST_X, F + 1.62, -IZ + WIN0, 0, 0.6, 0.45, { w: 1024, h: 768 }, P.woodDark, CHEST_X, -1.2);
    // on the wing's back wall right of the pegboard, facing the room (the follow camera sees the side walls edge-on)
    frame("frame-2", 7.2, F + 1.55, -IZ + WIN0, 0, 0.45, 0.6, { w: 768, h: 1024 }, BRASS, 7.2, -1.75);
    frame("frame-3", IX + NOUT, F + 1.45, 1.45, Math.PI / 2, 0.8, 0.45, { w: 1280, h: 720 }, P.wood, HX + 0.7, 1.45);
    frame("digital", IX + NOUT, F + 1.45, -1.7, Math.PI / 2, 0.64, 0.4, { w: 1280, h: 800 }, 0x1c1c20, HX + 0.7, -1.7);

    // ── a lantern on the back wall, left of the pegboard (a fill in the shader, no light of its own) ──
    const lx = WLAMP_X, ly = WLAMP_Y, lzw = WLAMP_Z, wz = -IZ + WIN0;
    put(box(0.1, 0.16, 0.02, lx, ly + 0.3, wz + 0.01), IRON);
    put(box(0.03, 0.03, lzw - wz, lx, ly + 0.3, (wz + lzw) / 2), IRON);
    put(cyl(0.004, 0.004, 0.1, lx, ly + 0.24, lzw, 0, 0, 0, 4), IRON);
    put(cone(0.075, 0.07, lx, ly + 0.13, lzw), IRON);
    put(cyl(0.06, 0.065, 0.025, lx, ly - 0.06, lzw), IRON);
    if (!lo) for (const cx of [-0.045, 0.045]) for (const cz of [-0.045, 0.045]) put(box(0.01, 0.15, 0.01, lx + cx, ly + 0.02, lzw + cz), IRON);
    putter(group, bulbMat, 0)(cyl(0.042, 0.042, 0.13, lx, ly + 0.02, lzw), 0xffffff);
    halos.push({ x: lx, y: ly + 0.02, z: lzw, s: 0.42 });
  }

  // ── the Chest of Wonders, back wall right of the hearth ────────────────────
  const chest = new THREE.Group();
  chest.name = "kgw-chest";
  chest.position.set(CHEST_X, F, CHEST_Z);
  group.add(chest);
  const lid = new THREE.Group();
  lid.name = "kgw-chest-lid";
  lid.position.set(0, 0.43, -0.275); // the back hinge line
  chest.add(lid);
  {
    const cp = putter(chest, vcMat, 0.012), lp = putter(lid, vcMat, 0.012), gp = putter(chest, chestGlowMat, 0);
    cp(rbox(0.94, 0.05, 0.59, 0.015, 0, 0.025, 0), P.woodDark);
    cp(rbox(0.9, 0.38, 0.55, 0.02, 0, 0.23, 0), CHEST_WOOD);
    for (const y of [0.16, 0.29]) cp(box(0.84, 0.008, 0.004, 0, y, 0.2765), P.woodDark);
    for (const x of [-0.3, 0.3]) cp(box(0.06, 0.4, 0.57, x, 0.225, 0), IRON);
    cp(box(0.92, 0.035, 0.57, 0, 0.4, 0), IRON);
    for (const sx of [-1, 1]) for (const sy of [0.07, 0.37]) for (const sz of [-1, 1]) cp(rbox(0.08, 0.08, 0.08, 0.015, sx * 0.43, sy, sz * 0.255), BRASS);
    cp(rbox(0.11, 0.13, 0.02, 0.008, 0, 0.27, 0.283), BRASS);
    gp(at(new THREE.CircleGeometry(0.016, 10), 0, 0.285, 0.2935), 0xffffff);
    gp(at(new THREE.PlaneGeometry(0.012, 0.04), 0, 0.26, 0.2935), 0xffffff);
    // The seam: light leaking from the gap under the lid; its top face is the glowing hoard once the lid opens.
    gp(box(0.88, 0.016, 0.53, 0, 0.425, 0), 0xffffff);
    const curve = lo ? 3 : 6;
    cp(at(new THREE.ExtrudeGeometry(starShape(0.065, 0.028, 5), { depth: 0.014, bevelEnabled: false, curveSegments: curve }), 0, 0.13, 0.272), BRASS);
    const leaf = new THREE.Shape();
    leaf.moveTo(0, -0.06);
    leaf.quadraticCurveTo(0.035, 0, 0, 0.06);
    leaf.quadraticCurveTo(-0.035, 0, 0, -0.06);
    for (const s of [-1, 1]) cp(at(new THREE.ExtrudeGeometry(leaf, { depth: 0.01, bevelEnabled: false, curveSegments: curve }), s * 0.17, 0.13, 0.272, 0, 0, s * 1.1), CHEST_CARVE);
    for (const x of [-0.3, 0.3]) cp(cyl(0.018, 0.018, 0.1, x, 0.43, -0.28, 0, 0, Math.PI / 2, 8), IRON);
    if (!lo) {
      for (const s of [-1, 1]) {
        const h = new THREE.TorusGeometry(0.05, 0.008, 4, 8, Math.PI);
        h.rotateZ(Math.PI);
        h.rotateY(Math.PI / 2);
        cp(at(h, s * 0.46, 0.3, 0), IRON);
        cp(box(0.012, 0.03, 0.12, s * 0.455, 0.3, 0), BRASS);
      }
    }
    const domeSeg = lo ? 8 : 16, domeY = 0.18 / 0.275;
    lp(box(0.9, 0.02, 0.55, 0, 0.01, 0.275), P.woodDark);
    const dome = new THREE.CylinderGeometry(0.275, 0.275, 0.9, domeSeg, 1, false, 0, Math.PI);
    dome.rotateZ(Math.PI / 2);
    dome.scale(1, domeY, 1);
    dome.translate(0, 0, 0.275);
    lp(dome, CHEST_WOOD);
    for (const x of [-0.3, 0.3]) {
      const b = new THREE.CylinderGeometry(0.284, 0.284, 0.06, domeSeg, 1, false, 0, Math.PI);
      b.rotateZ(Math.PI / 2);
      b.scale(1, domeY, 1);
      b.translate(x, 0, 0.275);
      lp(b, IRON);
    }
    lp(box(0.92, 0.03, 0.02, 0, 0.015, 0.555), IRON);
    lp(box(0.92, 0.03, 0.02, 0, 0.015, -0.005), IRON);
    for (const sx of [-1, 1]) for (const z of [0.03, 0.52]) lp(rbox(0.07, 0.07, 0.07, 0.012, sx * 0.43, 0.035, z), BRASS);
    lp(box(0.07, 0.1, 0.015, 0, -0.03, 0.562), BRASS); // hasp over the keyhole plate
  }

  flush();
  if (!minimal && halos.length) { // one additive, camera-facing quad per flame, a single draw
    const n = halos.length;
    const pos = new Float32Array(n * 12), cen = new Float32Array(n * 12), uvs = new Float32Array(n * 8);
    const idx: number[] = [];
    halos.forEach((hl, i) => {
      for (let c = 0; c < 4; c++) {
        const sx = c & 1 ? 0.5 : -0.5, sy = c & 2 ? 0.5 : -0.5, v = i * 4 + c;
        pos[v * 3] = sx * hl.s; pos[v * 3 + 1] = sy * hl.s;
        cen[v * 3] = hl.x; cen[v * 3 + 1] = hl.y; cen[v * 3 + 2] = hl.z;
        uvs[v * 2] = sx + 0.5; uvs[v * 2 + 1] = sy + 0.5;
      }
      const b = i * 4;
      idx.push(b, b + 1, b + 2, b + 2, b + 1, b + 3);
    });
    const hg = new THREE.BufferGeometry();
    hg.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    hg.setAttribute("aCenter", new THREE.BufferAttribute(cen, 3));
    hg.setAttribute("uv", new THREE.BufferAttribute(uvs, 2));
    hg.setIndex(idx);
    geos.push(hg);
    const hm = new THREE.Mesh(hg, haloMat);
    hm.name = "kgw-cabin-halo";
    hm.frustumCulled = false; // the quads are placed in the shader
    hm.renderOrder = 2;
    hm.matrixAutoUpdate = false;
    group.add(hm);
  }
  chest.traverse((c) => { if ((c as THREE.Mesh).isMesh) c.userData.kgwChest = true; });
  for (const s of stations) s.obj.traverse((c) => { if ((c as THREE.Mesh).isMesh) c.userData.kgwStation = s.id; });

  // ── footprints ─────────────────────────────────────────────────────────────
  // Both rooms share their depth, so one rectangle bounds them; the wall between is two colliders around the doorway.
  const bounds: KgwBox = { minX: -IX + 0.25, maxX: WX1 - 0.25, minZ: -IZ + 0.25, maxZ: IZ - 0.25 };
  const colliders: KgwBox[] = [
    { minX: IX, maxX: HX, minZ: -IZ, maxZ: WDOOR_Z - DOOR_W / 2 }, // the wall to the wing, behind the doorway
    { minX: IX, maxX: HX, minZ: WDOOR_Z + DOOR_W / 2, maxZ: IZ }, // and in front of it
    { minX: BENCH_X - 1.05, maxX: BENCH_X + 1.05, minZ: -IZ, maxZ: -IZ + 0.04 + 0.7 + 0.2 }, // workbench, vise handle included
    { minX: CRAFT_X - 0.75, maxX: CRAFT_X + 0.75, minZ: CRAFT_Z - 0.45, maxZ: CRAFT_Z + 0.45 }, // crafting table
    { minX: CRATE_X - WIN0 - 0.27, maxX: WX1, minZ: CRATE_Z - 0.25, maxZ: CRATE_Z + 0.25 }, // crate, under the right window
    rackFoot, // P-WORLDS.KG10: the rod rack
    { minX: 2.15, maxX: IX, minZ: -IZ, maxZ: -0.8 }, // bed
    { minX: 1.7, maxX: 2.7, minZ: 0.38, maxZ: 2.22 }, // table and both chairs
    { minX: -2.85, maxX: -0.28, minZ: -IZ, maxZ: -1.38 }, // stove or fireplace hearth, with the woodpile
    footprint(ROCKER_X, ROCKER_Z, ROCKER_YAW, 0.27, 0.42), // rocking chair
    { minX: -IX, maxX: -2.88, minZ: -2.47, maxZ: -1.33 }, // bookshelf
    { minX: -IX, maxX: -2.73, minZ: 0.33, maxZ: 2.32 }, // counter
    { minX: CHEST_X - 0.47, maxX: CHEST_X + 0.47, minZ: -IZ, maxZ: CHEST_Z + 0.3 }, // chest, lid swing included
  ];

  // ── state ──────────────────────────────────────────────────────────────────
  let openTarget = 0;
  let openT = 0;
  let glow = 0;
  let bellT = -1; // seconds since the bell was rung, -1 at rest
  let bellRings = 0; // P-WORLDS.KG3: how many times it was rung (the probe's proof; works with motion off too)
  const BELL_DUR = 1.6;

  return {
    group,
    style: o.style,
    floorY: F,
    bounds,
    colliders,
    surfaces,
    doorInside: new THREE.Vector3(0, F, 2.0),
    wingDoor: new THREE.Vector3((IX + HX) / 2, F, WDOOR_Z),
    porchSpot: new THREE.Vector3(0, F, 4.2),
    chest,
    stations,
    frames,
    rack: {
      group: rackMount,
      headroom: rackHead,
      mesh(g: THREE.BufferGeometry): THREE.Mesh {
        if (!g.hasAttribute("aSurf")) g.setAttribute("aSurf", new THREE.BufferAttribute(new Float32Array(g.getAttribute("position").count).fill(K_PLAIN), 1));
        const m = new THREE.Mesh(g, vcMat);
        m.userData.kgwStation = "rack" satisfies KgwStationId;
        return m;
      },
    },
    ringBell(): void {
      bellT = 0;
      bellRings++;
    },
    rings: () => bellRings,
    setHue(hue: string): void {
      loomMat.color.set(hue).multiplyScalar(LOOM_GAIN);
    },
    setDaylight(day: boolean): void {
      windowMat.color.copy(day ? WINDOW_DAY : WINDOW_NIGHT); // P-WORLDS.KG17 (ADR-0732)
    },
    setCutaway(on: boolean): void {
      front.visible = !on;
      roof.visible = !on;
      porchRoof.visible = !on;
    },
    setChestOpen(open: boolean): void {
      openTarget = open ? 1 : 0;
    },
    setChestGlow(level: number): void {
      glow = Math.min(1, Math.max(0, level));
      chestGlowMat.color.copy(GLOW_DARK).lerp(GLOW_HOT, glow);
    },
    update(tSec: number, dt: number, motion: boolean): void {
      const n1 = motion ? kit.noise1(tSec * 6.1) : 0;
      const n2 = motion ? kit.noise1(tSec * 15.7 + 3.1) : 0;
      const f = 0.86 + 0.1 * n1 + 0.05 * n2;
      fireLight.intensity = FIRE_I * f;
      fireMat.color.setScalar(0.8 + 0.3 * f);
      U.uKgwWarm.value = f;
      U.uKgwCabinInv.value.copy(group.matrixWorld).invert();
      if (motion) flameU.uKgwTime.value = tSec;
      flameU.uKgwFlameI.value = 1.5 * f;
      haloI.value = 0.35 * f;
      if (flame) {
        flame.scale.set(1 + 0.06 * n2, 0.85 + 0.25 * (0.5 + 0.5 * n1), 1 + 0.06 * n2);
        flame.rotation.y = 0.15 * n2;
      }
      if (lampLight) lampLight.intensity = LAMP_I * (0.95 + 0.04 * n2);
      if (openT !== openTarget) {
        if (motion) {
          const step = Math.max(0, dt) / 0.9;
          openT = openTarget > openT ? Math.min(openTarget, openT + step) : Math.max(openTarget, openT - step);
        } else openT = openTarget;
        lid.rotation.x = -CHEST_OPEN * kit.ease.inOut(openT);
      }
      if (glow > 0 && motion) chestGlowMat.color.copy(GLOW_DARK).lerp(GLOW_HOT, glow * (0.92 + 0.08 * Math.sin(tSec * 2.2)));
      if (bellT >= 0) {
        bellT += Math.max(0, dt);
        if (!motion || bellT >= BELL_DUR) {
          bellT = -1;
          bellPivot.rotation.x = 0;
          clapPivot.rotation.x = 0;
        } else {
          // a damped swing along the wall; the clapper lags it, so it strikes the lip on each turn
          const k = Math.exp(-bellT * 2.6), ph = bellT * Math.PI * 2 * 1.7;
          bellPivot.rotation.x = 0.3 * k * Math.sin(ph);
          clapPivot.rotation.x = 0.42 * k * Math.sin(ph - 1.2);
        }
      }
    },
    dispose(): void {
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
      for (const t of texs) t.dispose();
      fireLight.dispose();
      lampLight?.dispose();
      rackLight?.dispose();
    },
  };
}
