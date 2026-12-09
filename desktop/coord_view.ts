// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/coord_view.ts - P-COORD.1 (ADR-0785): the pure half of coordinator lanes that both the engine
// (coord.ts, dev.ts) and the renderer (the Settings card, the fleet card badge) read. No imports, no runtime
// globals, so the renderer's Node/DOM type-check can take its types without pulling in the Bun engine.

export const COORD_DEPTH_DEFAULT = 4;
export const COORD_DEPTH_MAX = 8;

/** The depth cap from settings: a whole number from 1 to COORD_DEPTH_MAX, else the default. */
export function coordMaxDepth(raw: unknown): number {
  return typeof raw === "number" && Number.isInteger(raw) && raw >= 1 && raw <= COORD_DEPTH_MAX ? raw : COORD_DEPTH_DEFAULT;
}

/** What GET /api/coord/settings answers (the Settings card). `off`: why the org turned coordinator agents off
 *  (coord.coordinatorOffReason, ADR-0804), else null. */
export interface CoordSettingsView { maxDepth: number; min: number; max: number; default: number; off: string | null }
export function coordSettingsView(stored: unknown, off: string | null = null): CoordSettingsView {
  return { maxDepth: coordMaxDepth(stored), min: 1, max: COORD_DEPTH_MAX, default: COORD_DEPTH_DEFAULT, off };
}
/** A depth the user picked, or null when it is not a whole number from 1 to COORD_DEPTH_MAX (refused, never clamped). */
export function parseCoordDepthInput(v: unknown): number | null {
  return typeof v === "number" && coordMaxDepth(v) === v ? v : null;
}

/** A worker lane's place in its coordinator's tree, as the fleet card shows it (`parent` is "master" or a lane id). */
export interface CoordLink { parent: string; parentName: string; depth: number }
