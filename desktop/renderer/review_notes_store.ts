// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/review_notes_store.ts - P-PERSIST.1 (ADR-0796): the unsent Review changes notes
// (lane_review_panel.ts, ADR-0782) kept across an app restart. PURE and DOM-free: the panel reads and writes the text
// through the renderer preference store (ui_prefs.ts, key REVIEW_NOTES_KEY), so the notes, quoted rows included,
// stay on this machine (the mirror in localStorage and the engine's own settings file), like every other preference.
//
//   parseReviewNotes      the stored text -> lane id -> notes; anything malformed reads as nothing (never throws)
//   serializeReviewNotes  the notes -> stored text within UI_PREF_MAX (oldest lanes, then oldest notes, give way)
//   keepLiveLanes         drop the notes of lanes the fleet no longer has
//   forgetLaneNotes       drop one removed lane's notes from the stored text (ADR-0796 amendment)
//   rematchNotes          re-find each note's rows in a loaded diff; a note read back after a restart whose rows are
//                         gone is removed and counted (a note written in this run keeps the quote the user saw)

import { findRows, NOTE_MAX_ROWS, type ReviewFile, type ReviewNote, type ReviewRow } from "../lane_review_model.ts";
import { UI_PREF_MAX, type UiPrefKey } from "./ui_pref_keys.ts";

export const REVIEW_NOTES_KEY = "lucid.reviewNotes.v1" satisfies UiPrefKey;
const VERSION = 1;
/** Lanes kept at most (the least recently changed go first). */
export const NOTES_MAX_LANES = 30;
/** Notes kept per lane at most (the oldest go first). */
export const NOTES_MAX_PER_LANE = 50;
export const NOTE_TEXT_MAX = 4000;
const PATH_MAX = 1024;
const LANE_ID_MAX = 200;

const lineNo = (v: unknown): v is number | null => v === null || (typeof v === "number" && Number.isSafeInteger(v) && v >= 0);

function readRow(x: unknown): ReviewRow | null {
  if (!x || typeof x !== "object" || !("kind" in x) || !("old" in x) || !("new" in x) || !("text" in x)) return null;
  const { kind, old, new: fresh, text } = x;
  if ((kind !== "ctx" && kind !== "add" && kind !== "del") || !lineNo(old) || !lineNo(fresh) || typeof text !== "string") return null;
  return { kind, old, new: fresh, text };
}

function readNote(x: unknown): ReviewNote | null {
  if (!x || typeof x !== "object" || !("path" in x) || !("rows" in x) || !("text" in x)) return null;
  const { path, rows, text } = x;
  if (typeof path !== "string" || !path || path.length > PATH_MAX) return null;
  if (typeof text !== "string" || !text.trim() || text.length > NOTE_TEXT_MAX) return null;
  if (!Array.isArray(rows) || !rows.length || rows.length > NOTE_MAX_ROWS) return null;
  const out: ReviewRow[] = [];
  for (const r of rows) {
    const row = readRow(r);
    if (!row) return null;
    out.push(row);
  }
  return { path, rows: out, text };
}

/** PURE: the stored text, read leniently: lane id -> its notes, the least recently changed lane first. Missing,
 *  malformed or another version reads as no notes; a malformed lane or note alone is skipped. Never throws. */
export function parseReviewNotes(raw: string | null): Map<string, ReviewNote[]> {
  const out = new Map<string, ReviewNote[]>();
  if (!raw) return out;
  let v: unknown;
  try { v = JSON.parse(raw); } catch { return out; }
  if (!v || typeof v !== "object" || !("v" in v) || v.v !== VERSION || !("lanes" in v)) return out;
  const lanes = v.lanes;
  if (!Array.isArray(lanes)) return out;
  for (const l of lanes.slice(-NOTES_MAX_LANES)) {
    if (!l || typeof l !== "object" || !("lane" in l) || !("notes" in l)) continue;
    const { lane, notes } = l;
    if (typeof lane !== "string" || !lane || lane.length > LANE_ID_MAX || !Array.isArray(notes)) continue;
    const kept: ReviewNote[] = [];
    for (const n of notes.slice(-NOTES_MAX_PER_LANE)) {
      const note = readNote(n);
      if (note) kept.push(note);
    }
    if (kept.length) { out.delete(lane); out.set(lane, kept); }
  }
  return out;
}

/** PURE: the text to store, or null when there is nothing to keep (the key is removed). Lanes keep their order (least
 *  recently changed first), bounded by NOTES_MAX_LANES and NOTES_MAX_PER_LANE; when the text would pass `max`
 *  characters the oldest lanes give way first, then the oldest notes of the one lane left. */
export function serializeReviewNotes(notes: ReadonlyMap<string, readonly ReviewNote[]>, max = UI_PREF_MAX): string | null {
  const lanes = [...notes].filter(([, list]) => list.length).slice(-NOTES_MAX_LANES)
    .map(([lane, list]) => ({ lane, notes: list.slice(-NOTES_MAX_PER_LANE).map((n) => ({ path: n.path, rows: n.rows.map((r) => ({ kind: r.kind, old: r.old, new: r.new, text: r.text })), text: n.text })) }));
  while (lanes.length) {
    const text = JSON.stringify({ v: VERSION, lanes });
    if (text.length <= max) return text;
    if (lanes.length > 1) lanes.shift();
    else if (lanes[0]!.notes.length > 1) lanes[0]!.notes.shift();
    else return null;
  }
  return null;
}

/** Drop the notes of every lane not in `live`. Returns whether any went. */
export function keepLiveLanes(notes: Map<string, unknown>, live: Iterable<string>): boolean {
  const keep = new Set(live);
  let changed = false;
  for (const lane of [...notes.keys()]) if (!keep.has(lane)) { notes.delete(lane); changed = true; }
  return changed;
}

/** PURE (ADR-0796 amendment): the stored text without `laneId`'s notes, for a lane the user removed. `undefined` when
 *  the text holds no notes of that lane (nothing to write); null when no lane is left (the key is removed). */
export function forgetLaneNotes(raw: string | null, laneId: string): string | null | undefined {
  const notes = parseReviewNotes(raw);
  if (!notes.delete(laneId)) return undefined;
  return serializeReviewNotes(notes);
}

/** Where a note sits in the dialog's loaded diff: file, hunk and row range. */
export type NoteAnchor = { file: number; hunk: number; from: number; to: number };

/** A note as the panel holds it: `restored` until a full diff first matched it after an app restart. */
export interface HeldNote extends ReviewNote { at: NoteAnchor | null; restored: boolean }

/** Re-find each note's rows in a loaded diff (in place). A restored note whose rows are gone is removed, unless the
 *  diff was cut short (`truncated`: its rows may sit in the part not shown). Returns how many were removed. */
export function rematchNotes(files: readonly ReviewFile[], notes: HeldNote[], truncated: boolean): number {
  let removed = 0;
  for (let i = notes.length - 1; i >= 0; i--) {
    const n = notes[i]!;
    n.at = findRows(files, n.path, n.rows);
    if (n.at) n.restored = false;
    else if (n.restored && !truncated) { notes.splice(i, 1); removed++; }
  }
  return removed;
}
