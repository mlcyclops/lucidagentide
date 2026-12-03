// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/renderer/kgw_load.ts - P-WORLDS.KG8 (ADR-0714): how hard the Knowledge World may draw while a long job (a
// chat-history ingest) shares the machine. Pure policy over the engine's load verdict (GET /api/kgw/system): blocked
// drops straight to the lightest level, strained steps down one level (and again if it stays strained), and a calm
// spell steps back up one level at a time, so the world never flickers between looks.

import type { SystemLevelView } from "./system_guard.ts";

/** 0: as the tier allows; 1: lighter (no bloom, pixel ratio 1, 30 fps); 2: lightest (lower resolution, 20 fps). */
export type KgwLoadLevel = 0 | 1 | 2;

export interface KgwLoadState { readonly level: KgwLoadLevel; readonly changedAt: number; readonly calmSince: number | null }

export const LOAD_START: KgwLoadState = Object.freeze({ level: 0, changedAt: 0, calmSince: null });
/** A strain that lasts this long at level 1 steps down again. */
export const STRAIN_HOLD_MS = 30_000;
/** A calm spell this long steps back up one level. */
export const CALM_HOLD_MS = 60_000;

/** The next state for the engine's verdict at `now` (null: the engine did not answer, nothing changes). */
export function nextLoad(s: KgwLoadState, verdict: SystemLevelView | null, now: number): KgwLoadState {
  if (!verdict) return s;
  if (verdict === "blocked") return s.level === 2 ? { ...s, calmSince: null } : { level: 2, changedAt: now, calmSince: null };
  if (verdict === "strained") {
    if (s.level === 0) return { level: 1, changedAt: now, calmSince: null };
    if (s.level === 1 && now - s.changedAt >= STRAIN_HOLD_MS) return { level: 2, changedAt: now, calmSince: null };
    return { ...s, calmSince: null };
  }
  if (s.level === 0) return s.calmSince === null ? s : { ...s, calmSince: null };
  const calm = s.calmSince ?? now;
  if (now - calm >= CALM_HOLD_MS) return { level: (s.level - 1) as KgwLoadLevel, changedAt: now, calmSince: now };
  return s.calmSince === calm ? s : { ...s, calmSince: calm };
}
