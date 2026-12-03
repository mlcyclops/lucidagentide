// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica.test.ts - P-WORLDS.KG12 (ADR-0717): the pure harmonica model.

import { describe, expect, test } from "bun:test";
import {
  BLOW, BLOW_KEYS, DEFAULT_HARMONICA, DRAW, DRAW_KEYS, HOLES, MASTERY, SONGS, SONG_REWARDS, accuracy, claimReward,
  dueRewards, fitSong, keyNote, midiOf, midiToHz, noteFor, noteName, parseHarmonica, parseSong, playNote, recordRun,
  startLesson, timeout, type HarmonicaSave, type Song,
} from "./kgw_harmonica.ts";

const mk = (text: string): Song => {
  const s = parseSong(text, { title: "Test", list: "pop" });
  if ("error" in s) throw new Error(s.error);
  return s;
};

describe("the harp", () => {
  test("Richter tuning in C", () => {
    expect(HOLES).toBe(10);
    expect([...BLOW]).toEqual([60, 64, 67, 72, 76, 79, 84, 88, 91, 96]);
    expect([...DRAW]).toEqual([62, 67, 71, 74, 77, 81, 83, 86, 89, 93]);
    expect(midiOf({ hole: 4, breath: "blow" })).toBe(72);
    expect(midiOf({ hole: 4, breath: "draw" })).toBe(74);
  });

  test("noteFor every playable pitch, blow preferred", () => {
    for (let h = 1; h <= 10; h++) {
      const b = BLOW[h - 1] ?? 0, d = DRAW[h - 1] ?? 0;
      expect(noteFor(b)).toEqual({ hole: h, breath: "blow" });
      if (d !== 67) expect(noteFor(d)).toEqual({ hole: h, breath: "draw" });
    }
    expect(noteFor(67)).toEqual({ hole: 3, breath: "blow" });
  });

  test("noteFor is null for unplayable pitches", () => {
    for (const m of [65, 69, 61, 59, 97, 66, 78, 0]) expect(noteFor(m)).toBeNull();
  });

  test("names and frequencies", () => {
    expect(midiToHz(69)).toBeCloseTo(440, 6);
    expect(midiToHz(81)).toBeCloseTo(880, 6);
    expect(noteName(60)).toBe("C4");
    expect(noteName(78)).toBe("F#5");
  });

  test("keyNote", () => {
    expect(BLOW_KEYS.length).toBe(10);
    expect(DRAW_KEYS.length).toBe(10);
    expect(keyNote("1")).toEqual({ hole: 1, breath: "blow" });
    expect(keyNote("0")).toEqual({ hole: 10, breath: "blow" });
    expect(keyNote("q")).toEqual({ hole: 1, breath: "draw" });
    expect(keyNote("P")).toEqual({ hole: 10, breath: "draw" });
    expect(keyNote("z")).toBeNull();
  });
});

describe("parseSong", () => {
  test("good song with rests and default beats", () => {
    const s = mk("C5/1 E5/0.5 R/2 G5");
    expect(s.steps).toEqual([{ midi: 72, beats: 1 }, { midi: 76, beats: 0.5 }, { midi: 0, beats: 2 }, { midi: 79, beats: 1 }]);
    expect(s.user).toBe(true);
    expect(s.id.startsWith("user:")).toBe(true);
  });

  test("sharps and flats", () => {
    expect(mk("F#4 Bb4 c5").steps.map((x) => x.midi)).toEqual([66, 70, 72]);
  });

  test("bad tokens and empty", () => {
    expect("error" in parseSong("C5 H5", { title: "x", list: "pop" })).toBe(true);
    expect("error" in parseSong("C5/0", { title: "x", list: "pop" })).toBe(true);
    expect("error" in parseSong("C5/", { title: "x", list: "pop" })).toBe(true);
    expect("error" in parseSong("   ", { title: "x", list: "pop" })).toBe(true);
    expect("error" in parseSong("R R", { title: "x", list: "pop" })).toBe(true);
    expect("error" in parseSong("C5", { title: "  ", list: "pop" })).toBe(true);
  });
});

describe("fitSong", () => {
  test("shift 0 when already playable", () => {
    const s = mk("C5 D5 E5");
    expect(fitSong(s)?.shift).toBe(0);
  });

  test("a song needing a shift", () => {
    const s = mk("F4 A4 C5"); // F4 and A4 do not exist on the harp
    const f = fitSong(s);
    expect(f).not.toBeNull();
    if (!f) return;
    expect(f.shift).not.toBe(0);
    expect(f.song.id).toBe(s.id);
    for (const st of f.song.steps) expect(noteFor(st.midi)).not.toBeNull();
  });

  test("an impossible song", () => {
    expect(fitSong(mk("C5 C#5 D5 D#5 E5 F5 F#5 G5"))).toBeNull();
  });

  test("every shipped song fits, 16..64 notes, credited, 10+ per list, unique ids", () => {
    expect(SONGS.filter((s) => s.list === "country").length).toBeGreaterThanOrEqual(10);
    expect(SONGS.filter((s) => s.list === "pop").length).toBeGreaterThanOrEqual(10);
    expect(new Set(SONGS.map((s) => s.id)).size).toBe(SONGS.length);
    for (const s of SONGS) {
      const notes = s.steps.filter((x) => x.midi > 0).length;
      expect({ id: s.id, ok: notes >= 16 && notes <= 64 && s.credit.length > 0 && fitSong(s) !== null }).toEqual({ id: s.id, ok: true });
    }
  });
});

describe("lessons", () => {
  const C = { hole: 4, breath: "blow" } as const;   // C5
  const D = { hole: 4, breath: "draw" } as const;   // D5
  const E = { hole: 5, breath: "blow" } as const;   // E5
  const song = mk("C5 R D5 E5");

  test("starts at the first playable step, skipping a leading rest", () => {
    expect(startLesson(mk("R C5")).at).toBe(1);
  });

  test("wait mode: hits, a wrong note counted once per step, rests skipped", () => {
    let s = startLesson(song);
    s = playNote(s, C);
    expect(s.at).toBe(2);
    s = playNote(s, E);
    s = playNote(s, E);
    expect(s.misses).toBe(1);
    expect(s.at).toBe(2);
    s = playNote(s, D);
    expect(s.at).toBe(3);
    s = playNote(s, E);
    expect(s.done).toBe(true);
    expect(s.results).toEqual(["hit", "miss", "hit"]);
    expect(s.hits).toBe(2);
    expect(accuracy(s)).toBeCloseTo(2 / 3, 6);
    expect(playNote(s, C)).toBe(s);
  });

  test("timed mode: wrong notes and timeouts advance", () => {
    let s = startLesson(song);
    s = playNote(s, D, { wait: false });
    expect(s.at).toBe(2);
    s = timeout(s);
    expect(s.at).toBe(3);
    s = playNote(s, E, { wait: false });
    expect(s.done).toBe(true);
    expect(s.results).toEqual(["miss", "miss", "hit"]);
    expect(accuracy(s)).toBeCloseTo(1 / 3, 6);
  });

  test("timeout after a wrong note in wait mode does not count twice", () => {
    let s = playNote(startLesson(song), E);
    s = timeout(s);
    expect(s.misses).toBe(1);
    expect(s.at).toBe(2);
  });

  test("a perfect run reaches mastery", () => {
    let s = startLesson(song);
    for (const n of [C, D, E]) s = playNote(s, n);
    expect(accuracy(s)).toBe(1);
    expect(accuracy(s)).toBeGreaterThanOrEqual(MASTERY);
    expect(MASTERY).toBe(0.9);
  });
});

describe("save and rewards", () => {
  test("recordRun: first mastery once, best kept", () => {
    let r = recordRun(DEFAULT_HARMONICA, "pop:twinkle", 0.95);
    expect(r.firstMastery).toBe(true);
    expect(r.best).toBe(true);
    r = recordRun(r.save, "pop:twinkle", 0.92);
    expect(r.firstMastery).toBe(false);
    expect(r.best).toBe(false);
    expect(r.save.best["pop:twinkle"]).toBe(0.95);
    expect(r.save.mastered).toEqual(["pop:twinkle"]);
    const low = recordRun(DEFAULT_HARMONICA, "pop:x", 0.5);
    expect(low.firstMastery).toBe(false);
    expect(low.save.mastered).toEqual([]);
  });

  test("parseHarmonica tolerance", () => {
    expect(parseHarmonica(null)).toEqual({ v: 1, best: {}, mastered: [], userSongs: [], claimed: [] });
    expect(parseHarmonica("junk").mastered).toEqual([]);
    const good = mk("C5 D5");
    const p = parseHarmonica({
      best: { a: 0.5, b: "x", c: 7 }, mastered: ["a", 3, "a"], claimed: ["lure:song-campfire", null],
      userSongs: [good, { title: "bad", steps: [{ midi: 300, beats: 1 }] }, { nope: 1 }, ...Array.from({ length: 50 }, (_, i) => ({ ...good, id: `user:s${i}` }))],
    });
    expect(p.best).toEqual({ a: 0.5, c: 1 });
    expect(p.mastered).toEqual(["a"]);
    expect(p.claimed).toEqual(["lure:song-campfire"]);
    expect(p.userSongs.length).toBe(40);
    expect(p.userSongs[0]?.steps).toEqual(good.steps);
    expect(p.userSongs[0]?.user).toBe(true);
  });

  test("rewards due and claimed", () => {
    expect(SONG_REWARDS.map((r) => r.design.id)).toEqual(["lure:song-campfire", "rod:song-troubadour", "lure:song-starlight"]);
    expect(SONG_REWARDS.map((r) => r.at)).toEqual([3, 6, 10]);
    const save = (n: number): HarmonicaSave => ({ ...DEFAULT_HARMONICA, mastered: Array.from({ length: n }, (_, i) => `s${i}`) });
    expect(dueRewards(save(2))).toEqual([]);
    expect(dueRewards(save(3)).map((r) => r.design.id)).toEqual(["lure:song-campfire"]);
    const claimed = claimReward(save(6), "lure:song-campfire");
    expect(dueRewards(claimed).map((r) => r.design.id)).toEqual(["rod:song-troubadour"]);
    expect(claimReward(claimed, "lure:song-campfire")).toBe(claimed);
    const rod = SONG_REWARDS[1];
    if (rod?.kind === "rod") expect(rod.design.build.reel).toBe("fly");
    else throw new Error("rod reward missing");
  });
});
