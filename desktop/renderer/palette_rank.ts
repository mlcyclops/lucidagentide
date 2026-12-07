// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/palette_rank.ts - P-SEARCH.1 (ADR-0746): the fuzzy ranking behind global search (the command
// palette). Pure and DOM-free so the order is unit-tested.
//
// Each item is scored with kg_search.scoreNode: exact title, prefix, word start, substring, then the hint and
// keywords (joined with "/" so each one counts as a path segment), then an in-order subsequence of the title
// ("osp" finds "Open Security panel"). A query of several words that does not match as a whole still matches
// when EVERY word matches somewhere ("dark theme" finds the Theme card through its keywords); the weakest word
// sets the score.
//
// Like fzf, where a word-start or substring match sits inside the title does not matter, only its kind: scoreNode's
// position penalty is folded away (scoreItem) and equal kinds go to the shorter title, so "vault" lands on "Credential
// vault" before "Vault destinations (Enterprise)". The subsequence tier keeps its tightness order. Then caller order.

import { scoreNode } from "./kg_search.ts";

/** Exact (1000), prefix (800), word start (600), substring (400), hint/keyword segment start (300), hint/keyword
 *  substring (200), then a title subsequence (100-150, tightness-ordered). The title and the hint/keywords are
 *  scored apart, so a late keyword hit can never fall into the subsequence range ("hello" in "windows hello"). */
function scoreItem(title: string, alt: string, q: string): number | null {
  const t = scoreNode(title, "", q);
  if (t !== null && t > 150) return t >= 800 ? t : t > 500 ? 600 : 400;
  const la = alt.toLowerCase();
  let at = la.indexOf(q);
  if (at !== -1) {
    for (; at !== -1; at = la.indexOf(q, at + 1)) if (at === 0 || "/#.\\_- ".includes(la[at - 1]!)) return 300;
    return 200;
  }
  return t;
}

export interface Rankable { title: string; hint?: string; keywords?: string }

/** Best match first. Empty query: every item, in the given order. */
export function rankPalette<T extends Rankable>(items: readonly T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...items];
  const words = q.split(/\s+/);
  const hits: Array<{ item: T; score: number }> = [];
  for (const item of items) {
    const alt = [item.hint, item.keywords].filter(Boolean).join("/");
    let score = scoreItem(item.title, alt, q);
    if (words.length > 1) {
      let weakest = Number.POSITIVE_INFINITY;
      for (const w of words) {
        const s = scoreItem(item.title, alt, w);
        if (s === null) { weakest = -1; break; }
        weakest = Math.min(weakest, s);
      }
      if (weakest >= 0 && weakest > (score ?? -1)) score = weakest; // the stronger of whole-query and per-word
    }
    if (score !== null) hits.push({ item, score });
  }
  return hits.sort((a, b) => b.score - a.score || a.item.title.length - b.item.title.length).map((h) => h.item);
}
