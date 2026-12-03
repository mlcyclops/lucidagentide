// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_daylight.ts - P-WORLDS.KG17 (ADR-0732): the Knowledge World's time of day, pure. The save's
// choice (night, day, or auto by the local clock), whether it is day now, and the two looks (the light, sky, fog,
// exposure and glow values kgw_scene and kgw_daylight_gfx apply). Anything else drawn in the world (a creature, a
// progress mark over the spit) reads timeLook(day) for its own glow and tint, so it sits right in both.
//
// The night look is the KG2 night's own numbers (kgw_scene's light, fog and sky before KG17); a change there must
// change NIGHT_LOOK in step, or the night drifts.

export type KgwTime = "night" | "day" | "auto";
export const KGW_TIMES: readonly KgwTime[] = ["night", "day", "auto"];
/** Auto is day from DAY_FROM_H:00 up to DAY_TO_H:00 local time. */
export const DAY_FROM_H = 7, DAY_TO_H = 19;

/** The save's choice and whether it is day now (what kgw_scene's timeOfDay() reports and onTimeOfDay sends). */
export interface KgwTimeOfDay { readonly mode: KgwTime; readonly day: boolean }

export const isKgwTime = (v: unknown): v is KgwTime => v === "night" || v === "day" || v === "auto";

/** Day now under `mode`: "day" and "night" are fixed; "auto" follows the local clock of `now` (ms or a Date). */
export function isDay(now: number | Date, mode: KgwTime): boolean {
  if (mode !== "auto") return mode === "day";
  const d = typeof now === "number" ? new Date(now) : now;
  const h = d.getHours();
  return h >= DAY_FROM_H && h < DAY_TO_H;
}

/** A linear RGB triple (shader units). */
export type Rgb = readonly [number, number, number];

/** Everything that differs between the night and the day. Hex strings are sRGB (THREE.Color takes them as such);
 *  Rgb triples are linear, written straight into shader uniforms. */
export interface KgwLook {
  readonly day: boolean;
  /** The sky gradient the plain water and the sea mirror (the sky shader draws its own from the same values). */
  readonly skyZenith: Rgb;
  readonly skyHorizon: Rgb;
  /** The scene's exp2 fog. */
  readonly fog: string;
  readonly fogDensity: number;
  /** The fog the unlit leaf cards fade into (linear; at night the KG1 leaf shader's own constant). */
  readonly leafFog: Rgb;
  readonly hemiSky: string;
  readonly hemiGround: string;
  readonly hemi: number;
  /** The key light: the moon by night, the sun by day. `keyDir` points toward it (normalized by the user). */
  readonly key: string;
  readonly keyIntensity: number;
  readonly keyDir: Rgb;
  /** The glint the lake and the sea take from the key light. */
  readonly glint: string;
  /** scene.environmentIntensity for the prefiltered sky. */
  readonly env: number;
  /** renderer.toneMappingExposure (ACES). */
  readonly exposure: number;
  readonly bloom: { readonly strength: number; readonly radius: number; readonly threshold: number };
  /** Multipliers on the knowledge graph's light: the leaf cards, the veins and their packets, the leaf halos. */
  readonly leafGlow: number;
  readonly veinGlow: number;
  readonly haloGlow: number;
  /** The lake mist's strength (0: hidden) and color. */
  readonly mist: number;
  readonly mistColor: string;
  /** The cabin's warm light on the flora, times its night color. */
  readonly warm: number;
  /** Fireflies fly (only by night). */
  readonly fireflies: boolean;
  /** For other modules: a multiplier for self-lit props and markers (a progress mark, a creature's eyes). */
  readonly propGlow: number;
  /** The final grade's saturation (after the ACES curve, which greys bright colors). */
  readonly saturation: number;
  /** The far treeline's color (black against the night; a sunlit pine green by day). */
  readonly treeline: string;
}

export const NIGHT_LOOK: KgwLook = Object.freeze<KgwLook>({
  day: false,
  skyZenith: [0.003, 0.006, 0.02],
  skyHorizon: [0.045, 0.066, 0.12],
  fog: "#0b1630",
  fogDensity: 0.0105,
  leafFog: [0.043, 0.086, 0.188],
  hemiSky: "#5a74b8",
  hemiGround: "#14261a",
  hemi: 0.6,
  key: "#b8c8ff",
  keyIntensity: 1.3,
  keyDir: [-0.4, 0.3, -0.87],
  glint: "#b8c8ff",
  env: 0.38,
  exposure: 1.15,
  bloom: Object.freeze({ strength: 0.6, radius: 0.5, threshold: 0.86 }),
  leafGlow: 1,
  veinGlow: 1,
  haloGlow: 1,
  mist: 0.16,
  mistColor: "#7f93bd",
  warm: 1,
  fireflies: true,
  propGlow: 1,
  saturation: 1.08,
  treeline: "#0e1a13",
});

/** A clear, sunny afternoon: a saturated blue overhead fading to a pale blue (never grey) horizon, a warm sun about 24
 *  degrees up over the lake, 30 degrees left of straight out from the porch (so the cabin's face, the porch and the
 *  grove are sunlit, and the sun and its warm glow hang in the view out over the lake from the dock), a light sky fill
 *  (so the sunlit side reads), thin pale-blue haze, no mist, the glow toned down but bright, the grade's saturation up
 *  against the ACES curve's greying. */
export const DAY_LOOK: KgwLook = Object.freeze<KgwLook>({
  day: true,
  skyZenith: [0.06, 0.22, 0.7],
  skyHorizon: [0.45, 0.62, 0.85],
  fog: "#b9d2ee",
  fogDensity: 0.003,
  leafFog: [0.485, 0.645, 0.855],
  hemiSky: "#cde0ff",
  hemiGround: "#6a6a3c",
  hemi: 0.5,
  key: "#ffe2b8",
  keyIntensity: 3.0,
  keyDir: [-0.46, 0.41, 0.79],
  glint: "#fff0d6",
  env: 0.35,
  exposure: 0.88,
  bloom: Object.freeze({ strength: 0.28, radius: 0.4, threshold: 2.8 }),
  leafGlow: 0.78,
  veinGlow: 0.8,
  haloGlow: 0.45,
  mist: 0,
  mistColor: "#e6edf5",
  warm: 0.12,
  fireflies: false,
  propGlow: 0.6,
  saturation: 1.22,
  treeline: "#2f5a2a",
});

export const timeLook = (day: boolean): KgwLook => (day ? DAY_LOOK : NIGHT_LOOK);

/** sRGB #rrggbb to linear RGB (the transfer THREE.Color applies to a hex). */
export function hexToLinear(hex: string): Rgb {
  const n = parseInt(hex.slice(1), 16);
  const ch = (v: number): number => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  return [ch((n >> 16) & 255), ch((n >> 8) & 255), ch(n & 255)];
}

/** Rec. 709 luminance of a linear triple. */
export const luma = (c: Rgb): number => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
