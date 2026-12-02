// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica.ts - P-WORLDS.KG12 (ADR-0717): the pure harmonica model of the Knowledge World: a
// 10-hole diatonic in C (Richter tuning), the keyboard layout of the holes, the shipped public-domain songs (two
// lists), the song text notation, transposition onto the harp (fitSong), the lesson scoring, the tolerant save and the
// song rewards. No DOM, no audio, no three.
//
// Notation (parseSong): space separated tokens "C5/1 E5/0.5 R/1": a note name with # or b and an octave, or R for a
// rest, then an optional slash and beats (default 1).
//
// Lessons: LessonState.at always points at the next playable step (rests are skipped); `t` counts the wrong notes
// played on the current step (a step is counted as a miss once, however many wrong notes).

import type { LureBuild, LureDesign, RodBuild, RodDesign } from "./kgw_tackle.ts";

// ------------------------------------------------------------------------------------------------ the harp

export type Breath = "blow" | "draw";
export interface HarpNote { hole: number; breath: Breath }
export const HOLES = 10;
export const KEY_OF = "C";
/** A 10-hole diatonic in C, Richter tuning, as MIDI numbers (C4 = 60). */
export const BLOW: readonly number[] = Object.freeze([60, 64, 67, 72, 76, 79, 84, 88, 91, 96]);
export const DRAW: readonly number[] = Object.freeze([62, 67, 71, 74, 77, 81, 83, 86, 89, 93]);

export function midiOf(n: HarpNote): number {
  const row = n.breath === "blow" ? BLOW : DRAW;
  return row[n.hole - 1] ?? 0;
}

/** The hole and breath that play this pitch; blow is preferred when both do (G4: 3 blow, not 2 draw). */
export function noteFor(midi: number): HarpNote | null {
  const b = BLOW.indexOf(midi);
  if (b >= 0) return { hole: b + 1, breath: "blow" };
  const d = DRAW.indexOf(midi);
  if (d >= 0) return { hole: d + 1, breath: "draw" };
  return null;
}

export const midiToHz = (m: number): number => 440 * Math.pow(2, (m - 69) / 12);
const NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"] as const;
export const noteName = (m: number): string => `${NAMES[((m % 12) + 12) % 12] ?? "C"}${Math.floor(m / 12) - 1}`;

/** The keyboard: blow on the number row, draw on the QWERTY row, holes 1..10 left to right. */
export const BLOW_KEYS: readonly string[] = Object.freeze(["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]);
export const DRAW_KEYS: readonly string[] = Object.freeze(["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"]);

export function keyNote(key: string): HarpNote | null {
  const k = key.toLowerCase();
  const b = BLOW_KEYS.indexOf(k);
  if (b >= 0) return { hole: b + 1, breath: "blow" };
  const d = DRAW_KEYS.indexOf(k);
  if (d >= 0) return { hole: d + 1, breath: "draw" };
  return null;
}

// ------------------------------------------------------------------------------------------------ songs

export type SongList = "country" | "pop";
export interface SongStep { midi: number; beats: number }
export interface Song { id: string; title: string; list: SongList; credit: string; bpm: number; steps: readonly SongStep[]; user?: true }

const TITLE_MAX = 60;
const TOKENS_MAX = 256;
const STEP_RE = /^(?:(R)|([A-Ga-g])([#b]?)(-?\d))(?:\/(\d*\.?\d+))?$/;
const PITCH: Readonly<Record<string, number>> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };

const slug = (s: string): string => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "song";
const clampBpm = (n: number): number => Math.max(40, Math.min(240, Math.round(n)));

export function parseSong(text: string, o: { title: string; list: SongList; bpm?: number }): Song | { error: string } {
  const title = o.title.trim().slice(0, TITLE_MAX);
  if (!title) return { error: "Give the song a title." };
  const tokens = text.trim().split(/\s+/).filter((t) => t.length > 0);
  if (tokens.length === 0) return { error: "Type some notes, like C5/1 E5/0.5 G5/0.5." };
  if (tokens.length > TOKENS_MAX) return { error: `Too many notes (at most ${TOKENS_MAX}).` };
  const steps: SongStep[] = [];
  for (const tok of tokens) {
    const m = STEP_RE.exec(tok);
    if (!m) return { error: `Cannot read "${tok}".` };
    const beats = m[5] === undefined ? 1 : Number(m[5]);
    if (!Number.isFinite(beats) || beats <= 0 || beats > 16) return { error: `Bad beats in "${tok}".` };
    if (m[1]) { steps.push({ midi: 0, beats }); continue; }
    const letter = (m[2] ?? "C").toUpperCase();
    const acc = m[3] === "#" ? 1 : m[3] === "b" ? -1 : 0;
    const midi = (Number(m[4]) + 1) * 12 + (PITCH[letter] ?? 0) + acc;
    if (midi < 1 || midi > 127) return { error: `Note out of range in "${tok}".` };
    steps.push({ midi, beats });
  }
  if (!steps.some((s) => s.midi > 0)) return { error: "The song needs at least one note." };
  return { id: `user:${slug(title)}`, title, list: o.list, credit: "Your song", bpm: clampBpm(o.bpm ?? 100), steps, user: true };
}

const playable = (s: Song, shift: number): boolean => s.steps.every((st) => st.midi === 0 || noteFor(st.midi + shift) !== null);
const middle = (s: Song, shift: number): number => s.steps.reduce((n, st) => {
  const h = st.midi === 0 ? null : noteFor(st.midi + shift);
  return h && h.hole >= 4 && h.hole <= 7 ? n + 1 : n;
}, 0);

/** Transposes by -24..24 semitones so every note is playable: the shift closest to 0, then the most notes in holes 4..7. */
export function fitSong(s: Song): { song: Song; shift: number } | null {
  let best: { shift: number; mid: number } | null = null;
  for (let d = 0; d <= 24; d++) {
    for (const shift of d === 0 ? [0] : [d, -d]) {
      if (!playable(s, shift)) continue;
      const mid = middle(s, shift);
      if (!best || mid > best.mid) best = { shift, mid };
    }
    if (best) break;
  }
  if (!best) return null;
  if (best.shift === 0) return { song: s, shift: 0 };
  const shift = best.shift;
  return { song: { ...s, steps: s.steps.map((st) => ({ midi: st.midi === 0 ? 0 : st.midi + shift, beats: st.beats })) }, shift };
}

function song(id: string, title: string, list: SongList, credit: string, bpm: number, text: string): Song {
  const p = parseSong(text, { title, list, bpm });
  if ("error" in p) throw new Error(`kgw_harmonica: song ${id}: ${p.error}`);
  return Object.freeze({ id: `${list}:${id}`, title, list, credit, bpm: p.bpm, steps: Object.freeze(p.steps) });
}

/** The shipped songs: public-domain melodies only (traditional, or first published in the U.S. before 1930). */
export const SONGS: readonly Song[] = Object.freeze([
  // Country and folk classics
  song("oh-susanna", "Oh! Susanna", "country", "Stephen Foster, 1848", 112,
    "C5/0.5 D5/0.5 E5 G5 G5/1.5 A5/0.5 G5 E5 C5/1.5 D5/0.5 E5 E5 D5 C5 D5/3 " +
    "C5/0.5 D5/0.5 E5 G5 G5/1.5 A5/0.5 G5 E5 C5/1.5 D5/0.5 E5 E5 D5 D5 C5/3"),
  song("red-river-valley", "Red River Valley", "country", "Traditional", 96,
    "G4/0.5 C5/0.5 E5 E5 E5 D5/0.5 E5/0.5 D5 C5/3 G4/0.5 C5/0.5 E5 C5 E5 G5/0.5 F5/0.5 E5 D5/3 " +
    "G5/0.5 F5/0.5 E5 E5 D5 E5/0.5 F5/0.5 A5 G5/3 F5/0.5 F5/0.5 E5 D5 C5 D5/0.5 E5/0.5 D5 C5/3"),
  song("home-on-the-range", "Home on the Range", "country", "Daniel E. Kelley and Brewster M. Higley, 1873", 100,
    "G5 G5 C6 D6 E6/2 C6/0.5 B5/0.5 A5 F6 F6 F6/3 E6 F6 G6/2 E6 C6 C6/0.5 B5/0.5 C6 D6 C6/3"),
  song("amazing-grace", "Amazing Grace", "country", "John Newton, 1779 (tune New Britain, 1829)", 84,
    "G5 C6/2 E6/0.5 C6/0.5 E6/2 D6 C6/2 A5 G5/2 G5 C6/2 E6/0.5 C6/0.5 E6/2 D6 G6/3 " +
    "G6/2 E6 G6/1.5 E6/0.5 C6 E6/2 D6 C6/2 A5 G5/2 G5 C6/2 E6/0.5 C6/0.5 E6/2 D6 C6/3"),
  song("camptown-races", "Camptown Races", "country", "Stephen Foster, 1850", 120,
    "G5/0.5 G5/0.5 E5/0.5 G5/0.5 A5/0.5 G5/0.5 E5 E5/0.5 D5/1.5 E5/0.5 D5/1.5 " +
    "G5/0.5 G5/0.5 E5/0.5 G5/0.5 A5/0.5 G5/0.5 E5 D5/0.5 E5/0.5 D5/0.5 C5/2.5 " +
    "C5/1.5 E5/0.5 G5/0.5 C6/3.5 A5/1.5 C6/0.5 A5/0.5 G5/3.5"),
  song("coming-round-the-mountain", "She'll Be Coming 'Round the Mountain", "country", "Traditional", 116,
    "G5/0.5 A5/0.5 C6 C6 C6 C6/0.5 A5/0.5 G5/0.5 E5/0.5 G5/0.5 C6/2.5 " +
    "C6/0.5 D6/0.5 E6 E6 E6 E6/0.5 G6/0.5 E6/0.5 D6/0.5 C6/0.5 D6/2.5"),
  song("clementine", "Oh My Darling, Clementine", "country", "Traditional (Percy Montrose, 1884)", 104,
    "C5/0.75 C5/0.25 C5 G4 E5/0.75 E5/0.25 E5 C5 C5/0.75 E5/0.25 G5/1.5 G5/0.5 F5/0.5 E5/0.5 D5/2 " +
    "D5/0.5 E5/0.5 F5 F5 E5/0.5 D5/0.5 E5 C5 C5/0.75 E5/0.25 D5 G4 B4/0.5 D5/0.5 C5/2"),
  song("shenandoah", "Shenandoah", "country", "Traditional", 72,
    "G4 C5 C5/0.5 C5/1.5 D5/0.5 E5/0.5 F5/0.5 A5/2.5 G5 C6 B5 A5/2 G5/0.5 A5/0.5 G5/0.5 E5/0.5 G5/3 " +
    "G5 A5 A5/2 A5 E5 G5 E5/0.5 D5/0.5 C5/3 D5 E5/1.5 C5/0.5 E5 A5 G5/1.5 C5/0.5 D5 E5/1.5 C5 D5 C5/4"),
  song("down-in-the-valley", "Down in the Valley", "country", "Traditional", 96,
    "G4 C5 E5 G5/2 E5 D5 E5 F5 E5/3 E5 G5 F5 E5 D5 C5 D5/3 " +
    "G4 B4 D5 F5/2 D5 C5 D5 E5 D5/3 D5 F5 E5 D5 B4 G4 C5/3"),
  song("buffalo-gals", "Buffalo Gals", "country", "Cool White, 1844", 112,
    "C5/0.5 C5/0.5 E5/0.5 G5/0.5 G5 E5/0.5 C5/0.5 D5/0.5 D5/0.5 B4/0.5 G4/0.5 D5 B4 " +
    "C5/0.5 C5/0.5 E5/0.5 G5/0.5 G5 E5/0.5 C5/0.5 D5/0.5 E5/0.5 D5/0.5 B4/0.5 C5/2"),
  // Pop culture classics
  song("ode-to-joy", "Ode to Joy", "pop", "Ludwig van Beethoven, 1824", 108,
    "E5 E5 F5 G5 G5 F5 E5 D5 C5 C5 D5 E5 E5/1.5 D5/0.5 D5/2 " +
    "E5 E5 F5 G5 G5 F5 E5 D5 C5 C5 D5 E5 D5/1.5 C5/0.5 C5/2"),
  song("saints", "When the Saints Go Marching In", "pop", "Traditional", 132,
    "C5 E5 F5 G5/4 C5 E5 F5 G5/4 C5 E5 F5 G5/2 E5/2 C5/2 E5/2 D5/4 " +
    "E5 E5 D5 C5/3 C5 E5/2 G5/2 G5 F5/3 E5 F5 G5/2 E5/2 C5/2 D5/2 C5/4"),
  song("twinkle", "Twinkle, Twinkle, Little Star", "pop", "Traditional (Jane Taylor, 1806)", 100,
    "C5 C5 G5 G5 A5 A5 G5/2 F5 F5 E5 E5 D5 D5 C5/2 G5 G5 F5 F5 E5 E5 D5/2 " +
    "G5 G5 F5 F5 E5 E5 D5/2 C5 C5 G5 G5 A5 A5 G5/2 F5 F5 E5 E5 D5 D5 C5/2"),
  song("jingle-bells", "Jingle Bells", "pop", "James Lord Pierpont, 1857", 120,
    "E5 E5 E5/2 E5 E5 E5/2 E5 G5 C5/1.5 D5/0.5 E5/4 F5 F5 F5/1.5 F5/0.5 F5 E5 E5 E5/0.5 E5/0.5 E5 D5 D5 E5 D5/2 G5/2 " +
    "E5 E5 E5/2 E5 E5 E5/2 E5 G5 C5/1.5 D5/0.5 E5/4 F5 F5 F5 F5 F5 E5 E5 E5/0.5 E5/0.5 G5 G5 F5 D5 C5/4"),
  song("happy-birthday", "Happy Birthday to You", "pop", "Mildred J. Hill and Patty Hill, 1893 (Good Morning to All)", 100,
    "G5/0.75 G5/0.25 A5 G5 C6 B5/2 G5/0.75 G5/0.25 A5 G5 D6 C6/2 " +
    "G5/0.75 G5/0.25 G6 E6 C6 B5 A5 F6/0.75 F6/0.25 E6 C6 D6 C6/2"),
  song("yankee-doodle", "Yankee Doodle", "pop", "Traditional", 120,
    "C6 C6 D6 E6 C6 E6 D6 G5 C6 C6 D6 E6 C6/2 B5/2 " +
    "C6 C6 D6 E6 F6 E6 D6 C6 B5 G5 A5 B5 C6/2 C6/2"),
  song("auld-lang-syne", "Auld Lang Syne", "pop", "Traditional (Robert Burns, 1788)", 84,
    "G5 C6/1.5 C6/0.5 C6 E6 D6/1.5 C6/0.5 D6 E6/0.5 D6/0.5 C6/1.5 C6/0.5 E6 G6 A6/3 " +
    "A6 G6/1.5 E6/0.5 E6 C6 D6/1.5 C6/0.5 D6 E6/0.5 D6/0.5 C6/1.5 A5/0.5 A5 G5 C6/3"),
  song("the-entertainer", "The Entertainer (theme, simplified)", "pop", "Scott Joplin, 1902", 96,
    "D5/0.5 E5/0.5 C6 E5/0.5 C6 E5/0.5 C6/3 C6/0.5 D6/0.5 E6/0.5 C6/0.5 D6/0.5 E6 B5/0.5 D6 C6/3 " +
    "D5/0.5 E5/0.5 C6 E5/0.5 C6 E5/0.5 C6/3 C6/0.5 D6/0.5 E6/0.5 C6/0.5 D6/0.5 E6 B5/0.5 D6 C6/3"),
  song("can-can", "Can-Can (Galop infernal, simplified)", "pop", "Jacques Offenbach, 1858", 144,
    "C5/2 D5/0.5 F5/0.5 E5/0.5 D5/0.5 G5 G5 G5/0.5 A5/0.5 E5/0.5 F5/0.5 D5 D5 " +
    "D5/0.5 F5/0.5 E5/0.5 D5/0.5 C5/0.5 C6/0.5 B5/0.5 A5/0.5 G5/0.5 F5/0.5 E5/0.5 D5/0.5 C5/2"),
  song("daisy-bell", "Daisy Bell (Bicycle Built for Two)", "pop", "Harry Dacre, 1892", 132,
    "G6/3 E6/3 C6/3 G5/3 A5 B5 C6 A5/2 C6 G5/6 D6/3 G6/3 E6/3 C6/3 A5 B5 C6 D6/2 E6 D6/6"),
  song("row-your-boat", "Row, Row, Row Your Boat", "pop", "Traditional (Eliphalet Oram Lyte, 1881)", 100,
    "C5 C5 C5/0.75 D5/0.25 E5 E5/0.75 D5/0.25 E5/0.75 F5/0.25 G5/2 " +
    "C6/0.333 C6/0.333 C6/0.333 G5/0.333 G5/0.333 G5/0.333 E5/0.333 E5/0.333 E5/0.333 C5/0.333 C5/0.333 C5/0.333 " +
    "G5/0.75 F5/0.25 E5/0.75 D5/0.25 C5/2"),
  song("pop-goes-the-weasel", "Pop Goes the Weasel", "pop", "Traditional", 116,
    "C5 C5/0.5 D5 D5/0.5 E5/0.5 G5/0.5 E5/0.5 C5 G4/0.5 C5 C5/0.5 D5 D5/0.5 E5/1.5 C5 G4/0.5 " +
    "C5 C5/0.5 D5 D5/0.5 E5/0.5 G5/0.5 E5/0.5 C5 A5/0.5 A5/1.5 D5 F5/0.5 E5/1.5 C5/1.5"),
]);

// ------------------------------------------------------------------------------------------------ lessons

export interface LessonState { song: Song; at: number; hits: number; misses: number; results: ("hit" | "miss")[]; t: number; done: boolean }

const nextPlayable = (song: Song, from: number): number => {
  let i = from;
  while (i < song.steps.length && (song.steps[i]?.midi ?? 0) === 0) i++;
  return i;
};

const advance = (s: LessonState, hits: number, misses: number, results: ("hit" | "miss")[]): LessonState => {
  const at = nextPlayable(s.song, s.at + 1);
  return { song: s.song, at, hits, misses, results, t: 0, done: at >= s.song.steps.length };
};

export function startLesson(song: Song): LessonState {
  const at = nextPlayable(song, 0);
  return { song, at, hits: 0, misses: 0, results: [], t: 0, done: at >= song.steps.length };
}

/** A played note against the expected step: the right pitch (its hole and breath) = hit, else miss. Wait mode (the
 *  default) holds the song until the right note is played; a wrong note still counts as a miss, once per step. */
export function playNote(s: LessonState, n: HarpNote, o?: { wait?: boolean }): LessonState {
  if (s.done) return s;
  const step = s.song.steps[s.at];
  if (!step) return { ...s, done: true };
  const wait = o?.wait ?? true;
  if (midiOf(n) === step.midi) {
    if (s.t > 0) return advance(s, s.hits, s.misses, s.results);
    return advance(s, s.hits + 1, s.misses, [...s.results, "hit"]);
  }
  if (!wait) {
    if (s.t > 0) return advance(s, s.hits, s.misses, s.results);
    return advance(s, s.hits, s.misses + 1, [...s.results, "miss"]);
  }
  if (s.t > 0) return { ...s, t: s.t + 1 };
  return { ...s, misses: s.misses + 1, results: [...s.results, "miss"], t: 1 };
}

/** Timed mode: the expected note passed unplayed (a miss, unless this step already counted one; advance). */
export function timeout(s: LessonState): LessonState {
  if (s.done) return s;
  if (s.t > 0) return advance(s, s.hits, s.misses, s.results);
  return advance(s, s.hits, s.misses + 1, [...s.results, "miss"]);
}

/** Hits over the song's playable notes, 0..1; a note counts only when played right in its turn. */
export function accuracy(s: LessonState): number {
  const total = s.song.steps.filter((st) => st.midi > 0).length;
  return total === 0 ? 0 : Math.min(1, s.hits / total);
}

export const MASTERY = 0.9;

// ------------------------------------------------------------------------------------------------ save

export interface HarmonicaSave { v: 1; best: Record<string, number>; mastered: string[]; userSongs: Song[]; claimed: string[] }
export const HARMONICA_KEY = "lucid.kgw.harmonica.v1";
export const DEFAULT_HARMONICA: HarmonicaSave = Object.freeze({ v: 1, best: {}, mastered: [], userSongs: [], claimed: [] }) as HarmonicaSave;
const USER_SONGS_MAX = 40;
const ID_MAX = 80;

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const idList = (v: unknown): string[] => Array.isArray(v)
  ? [...new Set(v.filter((x): x is string => typeof x === "string" && x.length > 0 && x.length <= ID_MAX))]
  : [];

function userSong(v: unknown): Song | null {
  if (!isRec(v) || typeof v.title !== "string" || !Array.isArray(v.steps)) return null;
  const list: SongList = v.list === "pop" ? "pop" : "country";
  const steps: SongStep[] = [];
  for (const st of v.steps) {
    if (!isRec(st)) return null;
    const midi = st.midi, beats = st.beats;
    if (typeof midi !== "number" || !Number.isInteger(midi) || midi < 0 || midi > 127) return null;
    if (typeof beats !== "number" || !Number.isFinite(beats) || beats <= 0 || beats > 16) return null;
    steps.push({ midi, beats });
  }
  if (steps.length === 0 || steps.length > TOKENS_MAX || !steps.some((s) => s.midi > 0)) return null;
  const title = v.title.trim().slice(0, TITLE_MAX);
  if (!title) return null;
  const id = typeof v.id === "string" && v.id.startsWith("user:") && v.id.length <= ID_MAX ? v.id : `user:${slug(title)}`;
  const bpm = typeof v.bpm === "number" && Number.isFinite(v.bpm) ? clampBpm(v.bpm) : 100;
  return { id, title, list, credit: "Your song", bpm, steps, user: true };
}

/** Tolerant: junk is dropped, never thrown; user songs are re-validated, at most 40, unique ids. */
export function parseHarmonica(v: unknown): HarmonicaSave {
  if (!isRec(v)) return { v: 1, best: {}, mastered: [], userSongs: [], claimed: [] };
  const best: Record<string, number> = {};
  if (isRec(v.best)) {
    for (const [k, a] of Object.entries(v.best)) {
      if (k.length > 0 && k.length <= ID_MAX && typeof a === "number" && Number.isFinite(a)) best[k] = Math.max(0, Math.min(1, a));
    }
  }
  const userSongs: Song[] = [];
  const seen = new Set<string>();
  if (Array.isArray(v.userSongs)) {
    for (const raw of v.userSongs) {
      if (userSongs.length >= USER_SONGS_MAX) break;
      const s = userSong(raw);
      if (s && !seen.has(s.id)) { seen.add(s.id); userSongs.push(s); }
    }
  }
  return { v: 1, best, mastered: idList(v.mastered), userSongs, claimed: idList(v.claimed) };
}

export function recordRun(s: HarmonicaSave, songId: string, acc: number): { save: HarmonicaSave; firstMastery: boolean; best: boolean } {
  const a = Math.max(0, Math.min(1, Number.isFinite(acc) ? acc : 0));
  const prev = s.best[songId];
  const isBest = prev === undefined || a > prev;
  const firstMastery = a >= MASTERY && !s.mastered.includes(songId);
  const save: HarmonicaSave = {
    ...s,
    best: isBest ? { ...s.best, [songId]: a } : s.best,
    mastered: firstMastery ? [...s.mastered, songId] : s.mastered,
  };
  return { save, firstMastery, best: isBest };
}

// ------------------------------------------------------------------------------------------------ rewards

export type SongReward =
  | { at: number; kind: "lure"; design: LureDesign; count: number }
  | { at: number; kind: "rod"; design: RodDesign; count: 1 };

const lureDesign = (id: string, name: string, build: LureBuild, quality: number): LureDesign =>
  Object.freeze({ id, name, build: Object.freeze(build), quality, made: 0 }) as LureDesign;
const rodDesign = (id: string, name: string, build: RodBuild): RodDesign =>
  Object.freeze({ id, name, build: Object.freeze(build), made: 0 }) as RodDesign;

/** Rewards by songs mastered. */
export const SONG_REWARDS: readonly SongReward[] = Object.freeze([
  Object.freeze({ at: 3, kind: "lure", count: 5, design: lureDesign("lure:song-campfire", "Campfire Blues Popper",
    { kind: "popper", body: 0x2e6db4, accent: 0xe67e22, pattern: "spots", size: "medium", hooks: "treble", finish: "matte" }, 0.9) }),
  Object.freeze({ at: 6, kind: "rod", count: 1, design: rodDesign("rod:song-troubadour", "Troubadour Fly Rod",
    { blank: "bamboo", lengthM: 2.6, power: "light", action: "moderate", handle: "wood", reel: "fly", color: 0xb8864b, wrap: 0x8e2b2b }) }),
  Object.freeze({ at: 10, kind: "lure", count: 5, design: lureDesign("lure:song-starlight", "Starlight Spoon",
    { kind: "spoon", body: 0xd8dce6, accent: 0x2b3f7a, pattern: "glitter", size: "medium", hooks: "single", finish: "glow" }, 0.95) }),
] as SongReward[]);

/** Rewards reached (songs mastered) and not yet claimed. */
export function dueRewards(s: HarmonicaSave): SongReward[] {
  return SONG_REWARDS.filter((r) => s.mastered.length >= r.at && !s.claimed.includes(r.design.id));
}

export function claimReward(s: HarmonicaSave, designId: string): HarmonicaSave {
  return s.claimed.includes(designId) ? s : { ...s, claimed: [...s.claimed, designId] };
}
