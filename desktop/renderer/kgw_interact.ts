// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_interact.ts - P-WORLDS.KG3 (ADR-0709): the Knowledge World's interaction core, pure (no DOM,
// no three). The cabin's workshop stations (the crafting table, the workbench, the bell and the wall frames), which one
// the avatar stands at, and the one-line prompt the world shows for it.

export type KgwStationId = "craft" | "bench" | "bell" | "frame-1" | "frame-2" | "frame-3" | "digital" | "rack";

export interface KgwStationDef { id: KgwStationId; label: string; verb: string; radius: number; blurb: string }

/** Tables reach a little farther than the wall things. */
const TABLE_R = 1.1;
const WALL_R = 0.9;

export const KGW_STATIONS: readonly KgwStationDef[] = [
  { id: "craft", label: "Crafting table", verb: "Craft ideas", radius: TABLE_R, blurb: "Weave what you know into something new on the idea loom." },
  { id: "bench", label: "Workbench", verb: "Use the workbench", radius: TABLE_R, blurb: "Tools for shaping and fixing the things you made." },
  { id: "bell", label: "Bell", verb: "Ring the bell", radius: WALL_R, blurb: "Ring it to call your guide." },
  { id: "frame-1", label: "Picture frame", verb: "Hang a picture", radius: WALL_R, blurb: "An empty frame waiting for a picture." },
  { id: "frame-2", label: "Picture frame", verb: "Hang a picture", radius: WALL_R, blurb: "An empty frame waiting for a picture." },
  { id: "frame-3", label: "Picture frame", verb: "Hang a picture", radius: WALL_R, blurb: "An empty frame waiting for a picture." },
  { id: "digital", label: "Digital frame", verb: "Set up the slideshow", radius: WALL_R, blurb: "A frame that shows your pictures one after another." },
  // P-WORLDS.KG10 (ADR-0715): the floor-standing rod rack in the workshop wing
  { id: "rack", label: "Rod rack", verb: "Look at your rods", radius: TABLE_R, blurb: "The rods you made, standing ready." },
];

const BY_ID = new Map<string, KgwStationDef>(KGW_STATIONS.map((d) => [d.id, d]));

export const stationDef = (id: string): KgwStationDef | null => BY_ID.get(id) ?? null;

/** The station the avatar is at: the nearest stand spot within its def's radius (world x/z), else null. Ties: lowest index. */
export function nearestStation(avatar: { x: number; z: number }, spots: readonly { id: KgwStationId; x: number; z: number }[]): KgwStationId | null {
  let best: KgwStationId | null = null;
  let bestD = Infinity;
  for (const s of spots) {
    const def = BY_ID.get(s.id);
    if (!def) continue;
    const d = Math.hypot(s.x - avatar.x, s.z - avatar.z);
    if (d <= def.radius && d < bestD) { best = s.id; bestD = d; }
  }
  return best;
}

/** The prompt line: "E  Craft ideas" style (the key, two spaces, the verb). */
export function stationPrompt(id: KgwStationId): string {
  return `E  ${stationDef(id)?.verb ?? ""}`;
}
