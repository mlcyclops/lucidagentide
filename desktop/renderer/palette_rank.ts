// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/palette_rank.ts - P-SEARCH.1 (ADR-0741): the fuzzy ranking behind global search (the command
// palette). Pure and DOM-free so the order is unit-tested.
//
// Each item is scored with kg_search.scoreNode: exact title, prefix, word start, substring, then the hint and
// keywords (joined with "/" so each one counts as a path segment), then an in-order subsequence of the title
// ("osp" finds "Open Security panel"). A query of several words that does not match as a whole still matches
// when EVERY word matches somewhere ("dark theme" finds the Theme card through its keywords); the weakest word
// sets the score. Ties keep the caller's order.

import { scoreNode } from "./kg_search.ts";

export interface Rankable { title: string; hint?: string; keywords?: string }

/** Best match first. Empty query: every item, in the given order. */
export function rankPalette<T extends Rankable>(items: readonly T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...items];
  const words = q.split(/\s+/);
  const hits: Array<{ item: T; score: number }> = [];
  for (const item of items) {
    const alt = [item.hint, item.keywords].filter(Boolean).join("/");
    let score = scoreNode(item.title, alt, q);
    if (words.length > 1) {
      let weakest = Number.POSITIVE_INFINITY;
      for (const w of words) {
        const s = scoreNode(item.title, alt, w);
        if (s === null) { weakest = -1; break; }
        weakest = Math.min(weakest, s);
      }
      if (weakest >= 0 && weakest > (score ?? -1)) score = weakest; // the stronger of whole-query and per-word
    }
    if (score !== null) hits.push({ item, score });
  }
  return hits.sort((a, b) => b.score - a.score).map((h) => h.item);
}
