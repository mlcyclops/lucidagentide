// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica_audio.test.ts - P-WORLDS.KG12 (ADR-0717): the player's timing (start times,
// lengths, rests, swing, tempo), the silent voice on a page with no AudioContext, and the player driving a voice.

import { describe, expect, test } from "bun:test";
import type { HarpNote, Song, SongStep } from "./kgw_harmonica.ts";
import { createHarpPlayer, createHarpVoice, scheduleOf, type HarpVoice } from "./kgw_harmonica_audio.ts";

const song = (steps: SongStep[], bpm = 120): Song => ({ id: "t", title: "Test", list: "pop", credit: "Traditional", bpm, steps });

describe("scheduleOf", () => {
  test("quarter notes at 120 bpm start every half second and last half a second", () => {
    const s = scheduleOf(song([{ midi: 60, beats: 1 }, { midi: 64, beats: 1 }, { midi: 67, beats: 2 }]), 120);
    expect(s.map((e) => e.midi)).toEqual([60, 64, 67]);
    expect(s.map((e) => e.at)).toEqual([0, 0.5, 1]);
    expect(s.map((e) => e.dur)).toEqual([0.5, 0.5, 1]);
  });

  test("rests keep their place (midi 0) and push the next note later", () => {
    const s = scheduleOf(song([{ midi: 60, beats: 1 }, { midi: 0, beats: 1 }, { midi: 62, beats: 0.5 }]), 60);
    expect(s).toHaveLength(3);
    expect(s[1]).toEqual({ at: 1, dur: 1, midi: 0 });
    expect(s[2]).toEqual({ at: 2, dur: 0.5, midi: 62 });
  });

  test("tempo: half the bpm doubles every time and length", () => {
    const steps: SongStep[] = [{ midi: 60, beats: 0.5 }, { midi: 62, beats: 0.5 }, { midi: 64, beats: 1.5 }, { midi: 65, beats: 0.5 }];
    const fast = scheduleOf(song(steps), 120);
    const slow = scheduleOf(song(steps), 60);
    fast.forEach((e, i) => {
      expect(slow[i]?.at).toBeCloseTo(e.at * 2, 9);
      expect(slow[i]?.dur).toBeCloseTo(e.dur * 2, 9);
    });
  });

  test("straight by default: eighths split the beat evenly", () => {
    const s = scheduleOf(song([{ midi: 60, beats: 0.5 }, { midi: 62, beats: 0.5 }]), 60);
    expect(s[0]?.dur).toBeCloseTo(0.5, 9);
    expect(s[1]?.at).toBeCloseTo(0.5, 9);
  });

  test("full swing is a 2:1 triplet feel on eighth pairs; notes on the beat never move", () => {
    const steps: SongStep[] = [{ midi: 60, beats: 0.5 }, { midi: 62, beats: 0.5 }, { midi: 64, beats: 1 }, { midi: 65, beats: 0.5 }, { midi: 67, beats: 0.5 }];
    const s = scheduleOf(song(steps), 60, 1);
    expect(s[0]?.dur).toBeCloseTo(2 / 3, 9);
    expect(s[1]?.at).toBeCloseTo(2 / 3, 9);
    expect(s[1]?.dur).toBeCloseTo(1 / 3, 9);
    expect(s[2]?.at).toBeCloseTo(1, 9);
    expect(s[2]?.dur).toBeCloseTo(1, 9);
    expect(s[3]?.at).toBeCloseTo(2, 9);
    expect(s[4]?.at).toBeCloseTo(2 + 2 / 3, 9);
  });

  test("a little swing moves the off-beat a little; a dotted quarter stretches to the swung eighth", () => {
    const s = scheduleOf(song([{ midi: 60, beats: 1.5 }, { midi: 62, beats: 0.5 }]), 60, 0.3);
    expect(s[1]?.at).toBeCloseTo(1.55, 9);
    expect(s[0]?.dur).toBeCloseTo(1.55, 9);
    expect(s[1]?.dur).toBeCloseTo(0.45, 9);
  });

  test("swing never changes the song's length and each note ends where the next starts", () => {
    const steps: SongStep[] = [0.5, 0.25, 0.25, 1, 0.75, 0.25, 1.5, 0.5, 2].map((beats, i) => ({ midi: i % 3 ? 60 + i : 0, beats }));
    for (const swing of [0, 0.15, 0.5, 1]) {
      const s = scheduleOf(song(steps), 90, swing);
      for (let i = 1; i < s.length; i++) expect(s[i]?.at).toBeCloseTo((s[i - 1]?.at ?? 0) + (s[i - 1]?.dur ?? 0), 9);
      const last = s[s.length - 1];
      expect((last?.at ?? 0) + (last?.dur ?? 0)).toBeCloseTo((7 * 60) / 90, 9);
      for (const e of s) expect(e.dur).toBeGreaterThanOrEqual(0);
    }
  });

  test("out-of-range swing is clamped; a bad bpm or beat count never yields NaN", () => {
    const steps: SongStep[] = [{ midi: 60, beats: 0.5 }, { midi: 62, beats: 0.5 }];
    expect(scheduleOf(song(steps), 60, 5)).toEqual(scheduleOf(song(steps), 60, 1));
    expect(scheduleOf(song(steps), 60, -1)).toEqual(scheduleOf(song(steps), 60, 0));
    const bad = scheduleOf(song([{ midi: 60, beats: Number.NaN }, { midi: 62, beats: 1 }]), 0);
    for (const e of bad) { expect(Number.isFinite(e.at)).toBe(true); expect(Number.isFinite(e.dur)).toBe(true); }
    expect(bad[0]?.dur).toBe(0);
  });
});

describe("with no AudioContext", () => {
  test("the voice is silent and never throws", () => {
    const v = createHarpVoice();
    const n: HarpNote = { hole: 4, breath: "blow" };
    expect(() => { v.noteOn(n, { velocity: 1 }); v.noteOff(n); v.allOff(); }).not.toThrow();
  });
});

describe("createHarpPlayer", () => {
  interface Recorder { voice: HarpVoice; ons: { n: HarpNote; at: number; slide: number }[]; offs: number; alls: number }
  const recorder = (): Recorder => {
    const r: Recorder = {
      ons: [],
      offs: 0,
      alls: 0,
      voice: {
        noteOn: (n, o) => { r.ons.push({ n, at: o?.at ?? 0, slide: o?.slide ?? 0 }); },
        noteOff: () => { r.offs++; },
        allOff: () => { r.alls++; },
      },
    };
    return r;
  };

  // The player keeps time on the page clock (performance.now) when there is no AudioContext, which fake timers do not
  // drive, so these tests run a very short song (600 bpm, about 0.7 s) in real time and await its onEnd.
  test("plays every note in order on the clock, calls back each step (rests as null), slides into long notes, then ends", async () => {
    const r = recorder();
    const p = createHarpPlayer(r.voice);
    const steps: SongStep[] = [{ midi: 72, beats: 1 }, { midi: 76, beats: 1 }, { midi: 0, beats: 1 }, { midi: 79, beats: 2 }, { midi: 72, beats: 1 }];
    const seen: [number, HarpNote | null][] = [];
    const ended = Promise.withResolvers<void>();
    p.play(song(steps, 600), { onStep: (i, n) => { seen.push([i, n]); }, onEnd: () => ended.resolve() });
    expect(p.playing()).toBe(true);
    await ended.promise;
    expect(p.playing()).toBe(false);
    expect(p.skipped()).toBe(0);
    expect(seen.map(([i]) => i)).toEqual([0, 1, 2, 3, 4]);
    expect(seen[2]?.[1]).toBeNull();
    expect(seen.filter(([, n]) => n !== null)).toHaveLength(4);
    expect(r.ons).toHaveLength(4);
    expect(r.offs).toBe(4);
    for (let i = 1; i < r.ons.length; i++) expect(r.ons[i]?.at ?? 0).toBeGreaterThan(r.ons[i - 1]?.at ?? 0);
    expect(r.ons.map((o) => o.slide > 0)).toEqual([false, false, true, false]);
  });

  test("tempo 2 plays the same song in half the time", () => {
    const r1 = recorder();
    const r2 = recorder();
    // both notes fall inside the first lookahead, so play() schedules them at once
    const steps: SongStep[] = [{ midi: 72, beats: 0.1 }, { midi: 76, beats: 0.1 }];
    const p1 = createHarpPlayer(r1.voice);
    const p2 = createHarpPlayer(r2.voice);
    p1.play(song(steps, 600), { swing: 0 });
    p2.play(song(steps, 600), { swing: 0, tempo: 2 });
    p1.stop();
    p2.stop();
    expect(r1.ons).toHaveLength(2);
    expect(r2.ons).toHaveLength(2);
    const gap1 = (r1.ons[1]?.at ?? 0) - (r1.ons[0]?.at ?? 0);
    const gap2 = (r2.ons[1]?.at ?? 0) - (r2.ons[0]?.at ?? 0);
    expect(gap1).toBeCloseTo(0.01, 6);
    expect(gap2).toBeCloseTo(0.005, 6);
  });

  test("stop silences the voice, ends without onEnd, and a stopped player is not playing", async () => {
    const r = recorder();
    const p = createHarpPlayer(r.voice);
    let ends = 0;
    let steps = 0;
    p.play(song([{ midi: 72, beats: 1 }, { midi: 76, beats: 1 }], 60), { onStep: () => { steps++; }, onEnd: () => { ends++; } });
    p.stop();
    expect(p.playing()).toBe(false);
    expect(r.alls).toBe(1);
    // past the first step's start (80 ms after play): proving a callback never comes needs the real clock
    const later = Promise.withResolvers<void>();
    setTimeout(later.resolve, 150);
    await later.promise;
    expect(ends).toBe(0);
    expect(steps).toBe(0);
    p.stop();
    expect(r.alls).toBe(1);
  });
});
