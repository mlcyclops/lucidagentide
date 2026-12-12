// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/review_notes_store.test.ts - P-PERSIST.1 (ADR-0796): unsent Review changes notes kept across an app
// restart. Pinned: the round trip, malformed text reading as nothing, the bounds, dropping removed lanes, and the rule
// that a note read back after a restart is removed when its lines are gone (while one written in this run is kept).

import { describe, expect, test } from "bun:test";
import type { ReviewFile, ReviewNote, ReviewRow } from "../lane_review_model.ts";
import { forgetLaneNotes, keepLiveLanes, NOTES_MAX_LANES, NOTES_MAX_PER_LANE, parseReviewNotes, rematchNotes, serializeReviewNotes, type HeldNote } from "./review_notes_store.ts";

const row = (n: number, text = `line ${n}`, kind: ReviewRow["kind"] = "add"): ReviewRow => ({ kind, old: kind === "add" ? null : n, new: kind === "del" ? null : n, text });
const note = (path: string, n: number, text = `note ${n}`): ReviewNote => ({ path, rows: [row(n), row(n + 1)], text });
const file = (path: string, rows: ReviewRow[]): ReviewFile => ({ path, status: "modified", hunks: [{ header: "@@ -1 +1 @@", rows }] });

describe("review notes store", () => {
  test("round trips every lane's notes in order", () => {
    const m = new Map([["lane-a", [note("src/a.ts", 3), note("src/b.ts", 9, "multi\nline")]], ["lane-b", [note("x.md", 1)]]]);
    const back = parseReviewNotes(serializeReviewNotes(m));
    expect([...back.keys()]).toEqual(["lane-a", "lane-b"]);
    expect(back.get("lane-a")).toEqual(m.get("lane-a")!);
    expect(back.get("lane-b")).toEqual(m.get("lane-b")!);
  });

  // ADR-0796 amendment: a removed lane's notes (quoted rows included) leave the stored text at once.
  test("forgetLaneNotes drops one removed lane and keeps the others; the last lane removes the key", () => {
    const raw = serializeReviewNotes(new Map([["lane-a", [note("src/a.ts", 3)]], ["lane-b", [note("x.md", 1)]]]));
    const left = forgetLaneNotes(raw, "lane-a");
    expect(typeof left).toBe("string");
    const back = parseReviewNotes(left as string);
    expect([...back.keys()]).toEqual(["lane-b"]);
    expect(left).not.toContain("src/a.ts");
    expect(forgetLaneNotes(left as string, "lane-b")).toBeNull();
    expect(forgetLaneNotes(left as string, "lane-gone")).toBeUndefined(); // nothing to write
    expect(forgetLaneNotes(null, "lane-a")).toBeUndefined();
  });

  test("nothing to keep serializes to null (the key is removed)", () => {
    expect(serializeReviewNotes(new Map())).toBeNull();
    expect(serializeReviewNotes(new Map([["lane-a", []]]))).toBeNull();
  });

  test("missing, corrupted or other-version text reads as no notes; a malformed note or lane alone is skipped", () => {
    for (const bad of [null, "", "{nope", "null", "[]", JSON.stringify({ v: 2, lanes: [] }), JSON.stringify({ v: 1, lanes: "x" })]) {
      expect(parseReviewNotes(bad).size).toBe(0);
    }
    const ok = note("a.ts", 1);
    const raw = JSON.stringify({ v: 1, lanes: [
      { lane: "lane-a", notes: [ok, { ...ok, rows: [] }, { ...ok, text: "  " }, { ...ok, rows: [{ ...row(1), kind: "weird" }] }, { ...ok, path: 5 }, "junk"] },
      { lane: "", notes: [ok] },
      { lane: "lane-b", notes: "x" },
      { lane: "lane-c", notes: [{ ...ok, rows: [{ ...row(2), old: -1 }] }] },
    ] });
    const back = parseReviewNotes(raw);
    expect([...back.keys()]).toEqual(["lane-a"]);
    expect(back.get("lane-a")).toEqual([ok]);
  });

  test("is bounded: lanes and notes per lane, and the text stays under the size limit with the oldest giving way", () => {
    const many = new Map(Array.from({ length: NOTES_MAX_LANES + 5 }, (_, i) => [`lane-${i}`, [note("a.ts", i)]] as [string, ReviewNote[]]));
    const lanes = parseReviewNotes(serializeReviewNotes(many));
    expect(lanes.size).toBe(NOTES_MAX_LANES);
    expect(lanes.has("lane-0")).toBe(false);
    expect(lanes.has(`lane-${NOTES_MAX_LANES + 4}`)).toBe(true);

    const long = new Map([["lane-a", Array.from({ length: NOTES_MAX_PER_LANE + 7 }, (_, i) => note("a.ts", i))]]);
    expect(parseReviewNotes(serializeReviewNotes(long)).get("lane-a")!.length).toBe(NOTES_MAX_PER_LANE);

    const big = (lane: string) => [lane, [{ path: "big.ts", rows: [row(1, "x".repeat(3000))], text: lane }]] as [string, ReviewNote[]];
    const text = serializeReviewNotes(new Map([big("old"), big("mid"), big("new")]), 8000);
    expect(text!.length).toBeLessThanOrEqual(8000);
    expect([...parseReviewNotes(text).keys()]).toEqual(["mid", "new"]);
    expect(serializeReviewNotes(new Map([big("only")]), 1000)).toBeNull(); // one note larger than the limit is not kept
  });

  test("keepLiveLanes drops the notes of lanes the fleet no longer has", () => {
    const m = new Map([["lane-a", [note("a.ts", 1)]], ["lane-b", [note("b.ts", 1)]]]);
    expect(keepLiveLanes(m, ["lane-b", "lane-z"])).toBe(true);
    expect([...m.keys()]).toEqual(["lane-b"]);
    expect(keepLiveLanes(m, ["lane-b"])).toBe(false);
  });

  test("a restored note whose lines are gone is removed; one written in this run, or any while the diff is cut short, is kept", () => {
    const files = [file("src/a.ts", [row(1), row(2), row(3), row(4)])];
    const held = (n: ReviewNote, restored: boolean): HeldNote => ({ ...n, at: null, restored });
    const notes = [held(note("src/a.ts", 2), true), held(note("src/a.ts", 7), true), held(note("src/a.ts", 7, "mine"), false), held(note("gone.ts", 1), true)];
    expect(rematchNotes(files, notes, false)).toBe(2);
    expect(notes.map((n) => n.text)).toEqual(["note 2", "mine"]);
    expect(notes[0]!.at).toEqual({ file: 0, hunk: 0, from: 1, to: 2 });
    expect(notes[0]!.restored).toBe(false); // matched once: from here on it is an ordinary note
    expect(notes[1]!.at).toBeNull();

    const cut = [held(note("src/a.ts", 7), true)];
    expect(rematchNotes(files, cut, true)).toBe(0);
    expect(cut).toHaveLength(1);
  });
});
