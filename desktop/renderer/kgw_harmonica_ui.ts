// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica_ui.ts - P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire. While the avatar
// plays by the fire (the camera on its face close-up), a panel sits at the bottom of the stage (section.kgw-harp,
// data-harp-* hooks; every button carries data-harp-act), no taller than about 46% of the stage so the face stays in
// view; its left column scrolls inside. The right column is a harmonica facing the user, drawn in SVG: 10 holes
// numbered 1 to 10 left to right, the blow key under each (1..0) and the draw key (Q..P), the note names on hover; a
// hole lights blue for blow and amber for draw while it sounds. Three tabs:
// - Listen: the two song lists ("Country and folk classics", "Pop culture classics", plus the user's own songs in
//   them), each row its title and credit; Play, Stop, Next, Shuffle, Play all; Zoom away (d.scene.faceCam("orbit"):
//   the camera orbits the fire while the agent plays and the panel shrinks to a mini bar with the song title, Stop or
//   Play all, and Zoom in, which calls faceCam("face")). The agent's notes light the holes and drive
//   d.scene.harpNote(n, 0.8); rests and the end call harpNote(null).
// - Play: free play with the keys (number row blow, QWERTY row draw) or a click on a hole (the top half blows, the
//   bottom half draws); a held key or pointer holds the note.
// - Lessons: pick a song, Wait mode (default: the song waits for the right note; the next note pulses with two more
//   stacked above it) or Timed mode with a speed (0.5x, 0.75x, 1x: the next three notes glide down a lane to their hole
//   on the song's schedule, scheduleOf). Each note shows an up arrow for blow or a down arrow for draw, the key letter
//   and the note name. Live accuracy and the step count; Listen first plays the opening phrase. At the end a result
//   card: accuracy, best, and "Mastered!" at MASTERY or better (recordRun through d.save / d.setSave, then
//   d.onMastered(song, acc, firstMastery)). Add your own song: the text notation (parseSong), a title and a list, kept
//   in the save's userSongs (at most 40).
// Keys are captured on the window in the capture phase only while the panel is open and not zoomed away, never while
// typing in a field. Esc goes through the world's handler, which calls escape(): it stops the playback (the agent or a
// timed lesson), then closes the song form, then closes the panel. With d.motion false (reduced motion) lane notes
// step instead of gliding and the next note does not pulse.
// The rules live in kgw_harmonica.ts and the sound in kgw_harmonica_audio.ts; this module owns the panel's state.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import {
  accuracy, BLOW_KEYS, DRAW_KEYS, fitSong, HOLES, keyNote, MASTERY, midiOf, noteFor, noteName, parseSong, playNote, recordRun, SONGS, startLesson,
  timeout,
  type HarmonicaSave, type HarpNote, type LessonState, type Song, type SongList, type SongStep,
} from "./kgw_harmonica.ts";
import { createHarpPlayer, createHarpVoice, scheduleOf, type HarpPlayer, type HarpVoice } from "./kgw_harmonica_audio.ts";

export interface KgwHarmonicaDeps {
  stage: HTMLElement;
  /** The harmonica save as stored. */
  save(): HarmonicaSave;
  /** The save changed here (a run recorded, a song added): the owner stores it. */
  setSave(s: HarmonicaSave): void;
  scene: { harpNote(n: HarpNote | null, breath01?: number): void; faceCam(m: "face" | "fire" | "orbit"): void };
  /** A lesson ended at MASTERY or better; `first` on the song's first mastery. */
  onMastered(song: Song, acc: number, first: boolean): void;
  /** The panel closed (its X, Esc, or close()). */
  onClose(): void;
  /** Motion allowed (false under reduced motion). */
  motion: boolean;
}

export type KgwHarmonicaMode = "listen" | "play" | "lesson";

export interface KgwHarmonicaProbe {
  open: boolean;
  mode: KgwHarmonicaMode | null;
  song: string | null;
  playing: boolean;
  accuracy: number | null;
  step: number;
  total: number;
  result: number | null;
  zoomedAway: boolean;
  /** The note the lesson expects now (null outside a lesson or when it is done). */
  next: HarpNote | null;
  /** The hole lit right now. */
  hole: number | null;
  /** The sheet music under the harmonica: its notes and rests, the step in focus (-1 none) and the step glowing. */
  staff: { notes: number; at: number; glow: number | null };
}

export interface KgwHarmonica {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: stops the playback, else closes the song form, else closes the panel (true); false when closed. */
  escape(): boolean;
  probe(): KgwHarmonicaProbe;
}

const LISTS: readonly { id: SongList; label: string }[] = [
  { id: "country", label: "Country and folk classics" },
  { id: "pop", label: "Pop culture classics" },
];
const SPEEDS: readonly number[] = [0.5, 0.75, 1];
const USER_SONGS_MAX = 40;
/** A timed note shows this long (song seconds) before it reaches its hole. */
const LEAD_S = 2.4;
/** A timed note counts when played this close (seconds) to its time. */
const WINDOW_S = 0.32;
/** The quiet before a timed lesson's first beat. */
const LEADIN_MS = 1800;
/** The pause between two songs of a list. */
const NEXT_GAP_MS = 900;
/** Listen first plays this many notes. */
const PHRASE_NOTES = 8;
/** Lane notes in view. */
const LANE_NOTES = 3;
/** With reduced motion a timed note moves in this many steps. */
const LANE_STEPS = 4;
const BREATH = 0.8;
/** The SVG harmonica: width, side margin, one hole's cell. */
const SVG_W = 520;
const SVG_PAD = 20;
const CELL = (SVG_W - SVG_PAD * 2) / HOLES;
const NOTATION_HELP = "Notes like C4/1 E4/0.5 G4/0.5 R/1: a note (C4, F#4, Bb4) or R for a rest, then a slash and its beats (1 when left out).";
const KEYS_HINT = "Blow: keys 1 to 0. Draw: Q to P. Hold a key to hold the note. Esc: stop, then close.";

const holeX = (h: number): number => SVG_PAD + (h - 0.5) * CELL;
const laneX = (h: number): string => `${((holeX(h) / SVG_W) * 100).toFixed(3)}%`;
const clamp01 = (v: number): number => Math.min(1, Math.max(0, v));
const pct0 = (v: number): string => `${Math.round(clamp01(v) * 100)}%`;
const keyOf = (n: HarpNote): string => ((n.breath === "blow" ? BLOW_KEYS : DRAW_KEYS)[n.hole - 1] ?? "").toUpperCase();
const arrowOf = (n: HarpNote): string => (n.breath === "blow" ? "\u2191" : "\u2193");
const noteText = (n: HarpNote): string => `hole ${n.hole} ${n.breath}, ${noteName(midiOf(n))} (key ${keyOf(n)})`;
const now = (): number => (typeof performance !== "undefined" ? performance.now() : Date.now());

function typing(t: EventTarget | null): boolean {
  return t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
}

function btn(act: string, label: string, o: { primary?: boolean; disabled?: boolean; title?: string; ic?: string; pressed?: boolean } = {}): string {
  const pressed = o.pressed === undefined ? "" : ` aria-pressed="${o.pressed}"`;
  return `<button type="button" class="btn-mini${o.primary ? " ok primary" : ""}" data-harp-act="${esc(act)}"${pressed}${o.disabled ? " disabled" : ""} title="${esc(o.title ?? label)}">${o.ic ? icon(o.ic, 12) : ""}<span>${esc(label)}</span></button>`;
}

function chip(act: string, label: string, on: boolean, o: { disabled?: boolean; title?: string } = {}): string {
  return `<button type="button" class="kgw-harp-chip" role="radio" aria-checked="${on}" data-harp-act="${esc(act)}"${o.disabled ? " disabled" : ""} title="${esc(o.title ?? label)}"><span>${esc(label)}</span></button>`;
}

// ------------------------------------------------------------------------------------------------ the sheet music

/** The staff under the harmonica: its height (px), the bottom line's y (E4), half a line gap (one diatonic step), and
 *  the baseline of the row of note names above it (between the harmonica and the staff). */
const STAFF_H = 94;
const STAFF_E4 = 74;
const STAFF_HALF = 3.5;
const STAFF_NAMES_Y = 12;
/** The first note's x (after the clef); a note's room grows with its beats (22 to 44 px). */
const STAFF_X0 = 46;
/** Steps above E4 drawn as they are (C6, two ledger lines up); higher notes an octave down, marked 8va. */
const STAFF_TOP = 12;
/** The note being played sits this far across the strip; the free-play trail keeps this many notes. */
const STAFF_FOCUS = 0.45;
const FREE_NOTES = 32;
/** Pitch class -> [letter index C=0..B=6, sharp]. */
const PC: readonly (readonly [number, boolean])[] = [[0, false], [0, true], [1, false], [1, true], [2, false], [3, false], [3, true], [4, false], [4, true], [5, false], [5, true], [6, false]];

/** One line of sheet music: a treble clef, then each step's note (or rest) left to right, each note's name (C4, F#5)
 *  in a row above the staff over it. Returns the row's markup and each step's x. Notes are `g.kgw-harp-sn` with
 *  data-staff-i (and data-breath when the harmonica plays it); the name is inside, so it glows with its note. */
export function staffRow(steps: readonly SongStep[], x0 = STAFF_X0): { html: string; xs: number[] } {
  const yOf = (step: number): number => STAFF_E4 - step * STAFF_HALF;
  let out = `<text class="kgw-harp-clef" x="4" y="${STAFF_E4 + 9}">\u{1D11E}</text>`;
  const xs: number[] = [];
  let x = x0;
  for (let i = 0; i < steps.length; i++) {
    const st = steps[i];
    if (!st) continue;
    xs[i] = x;
    if (st.midi <= 0) {
      const y = yOf(4);
      out += st.beats >= 2
        ? `<g class="kgw-harp-sn rest" data-staff-i="${i}"><rect x="${x - 4}" y="${y - 3}" width="8" height="3"/></g>`
        : `<g class="kgw-harp-sn rest" data-staff-i="${i}"><path d="M${x - 1.5} ${y - 9} l3.5 4.5 l-3.5 3.5 l3.5 4.5 l-2.5 -0.5 l-1.5 2.5"/></g>`;
    } else {
      const [letter, sharp] = PC[st.midi % 12] ?? [0, false];
      let step = (Math.floor(st.midi / 12) - 1) * 7 + letter - 30;
      const high = step > STAFF_TOP;
      if (high) step -= 7;
      const y = yOf(step), up = step < 4, hollow = st.beats >= 2;
      const sy = up ? y - 24 : y + 24, sx = up ? x + 4 : x - 4;
      let ledger = "";
      for (let s = -2; s >= step; s -= 2) ledger += `<line class="kgw-harp-ledger" x1="${x - 7}" x2="${x + 7}" y1="${yOf(s)}" y2="${yOf(s)}"/>`;
      for (let s = 10; s <= step; s += 2) ledger += `<line class="kgw-harp-ledger" x1="${x - 7}" x2="${x + 7}" y1="${yOf(s)}" y2="${yOf(s)}"/>`;
      const flag = st.beats <= 0.5 ? `<path class="kgw-harp-flag" d="M${sx} ${sy} q7 ${up ? 6 : -6} 5 ${up ? 13 : -13}"/>` : "";
      const n = noteFor(st.midi);
      out += `<g class="kgw-harp-sn${hollow ? " hollow" : ""}" data-staff-i="${i}"${n ? ` data-breath="${n.breath}"` : ""}>${ledger}`
        + `<text class="kgw-harp-sname" x="${x}" y="${STAFF_NAMES_Y}">${esc(noteName(st.midi))}</text>`
        + (sharp ? `<text class="kgw-harp-acc" x="${x - 10}" y="${y + 3.5}">\u266F</text>` : "")
        + `<ellipse cx="${x}" cy="${y}" rx="4.6" ry="3.3" transform="rotate(-20 ${x} ${y})"/>`
        + `<line class="kgw-harp-stem" x1="${sx}" x2="${sx}" y1="${y}" y2="${sy}"/>${flag}`
        + (high ? `<text class="kgw-harp-8va" x="${x}" y="${y - 6}">8va</text>` : "")
        + `</g>`;
    }
    x += Math.min(44, Math.max(22, 16 + 11 * st.beats));
  }
  return { html: out, xs };
}

/** The harmonica facing the user: cover plates, the comb with its 10 holes, the hole numbers, the keys under them. */
function harpSvg(): string {
  let holes = "";
  for (let h = 1; h <= HOLES; h++) {
    const x = holeX(h);
    const blow: HarpNote = { hole: h, breath: "blow" };
    const draw: HarpNote = { hole: h, breath: "draw" };
    const bn = noteName(midiOf(blow));
    const dn = noteName(midiOf(draw));
    holes += `<g class="kgw-harp-hg" data-harp-hole="${h}">
      <title>${esc(`Hole ${h}: blow ${bn} (key ${keyOf(blow)}), draw ${dn} (key ${keyOf(draw)})`)}</title>
      <text class="kgw-harp-num" x="${x}" y="25">${h}</text>
      <text class="kgw-harp-nn" x="${x}" y="25">${esc(bn)}</text>
      <rect class="kgw-harp-hole" x="${x - 14}" y="40" width="28" height="26" rx="5"/>
      <text class="kgw-harp-nn" x="${x}" y="89">${esc(dn)}</text>
      <text class="kgw-harp-kb" x="${x}" y="122">${esc(keyOf(blow))}</text>
      <text class="kgw-harp-kd" x="${x}" y="143">${esc(keyOf(draw))}</text>
      <rect class="kgw-harp-hit" data-harp-hit="blow" x="${x - CELL / 2}" y="0" width="${CELL}" height="53"/>
      <rect class="kgw-harp-hit" data-harp-hit="draw" x="${x - CELL / 2}" y="53" width="${CELL}" height="52"/>
    </g>`;
  }
  return `<svg class="kgw-harp-svg" data-harp-svg viewBox="0 0 ${SVG_W} 150" role="group" aria-label="Harmonica: 10 holes, click the top half of a hole to blow, the bottom half to draw">
    <rect class="kgw-harp-comb" x="10" y="32" width="${SVG_W - 20}" height="42" rx="4"/>
    <rect class="kgw-harp-plate" x="4" y="4" width="${SVG_W - 8}" height="32" rx="11"/>
    <rect class="kgw-harp-band" x="18" y="9" width="${SVG_W - 36}" height="3" rx="1.5"/>
    <rect class="kgw-harp-plate" x="4" y="70" width="${SVG_W - 8}" height="32" rx="11"/>
    <rect class="kgw-harp-band" x="18" y="94" width="${SVG_W - 36}" height="3" rx="1.5"/>
    <text class="kgw-harp-legend b" x="7" y="122">\u2191</text>
    <text class="kgw-harp-legend d" x="7" y="143">\u2193</text>
    ${holes}
  </svg>`;
}

/** The song's first PHRASE_NOTES notes (with the rests between them). */
function phraseOf(song: Song): Song {
  let n = 0;
  let end = song.steps.length;
  for (let i = 0; i < song.steps.length; i++) {
    if ((song.steps[i]?.midi ?? 0) > 0 && ++n >= PHRASE_NOTES) { end = i + 1; break; }
  }
  return { ...song, steps: song.steps.slice(0, end) };
}

function shuffled<T>(a: readonly T[]): T[] {
  const out = [...a];
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    const t = out[i];
    const u = out[j];
    if (t === undefined || u === undefined) continue;
    out[i] = u;
    out[j] = t;
  }
  return out;
}

interface Ui {
  panel: HTMLElement;
  sub: HTMLElement;
  tabs: HTMLElement;
  grid: HTMLElement;
  pane: HTMLElement;
  lane: HTMLElement;
  laneNotes: HTMLElement[];
  laneKeys: string[];
  svg: SVGSVGElement;
  holes: SVGGElement[];
  mini: HTMLElement;
  /** The lesson's live numbers (rebuilt with the pane) and the markup they show. */
  stats: HTMLElement | null;
  statsHtml: string;
  /** The sheet music under the harmonica: its strip, the row that slides, what it shows (a key), each step's note
   *  (null for a step it skipped), each step's x, the glowing step (-1 none) and the strip's width. */
  staff: HTMLElement;
  staffRow: SVGGElement;
  staffKey: string;
  staffNotes: (SVGGElement | null)[];
  staffXs: number[];
  staffNow: number;
  staffW: number;
  resize: ResizeObserver | null;
}

interface Lesson {
  /** The song as listed (its id records the run). */
  song: Song;
  /** The song transposed to fit the harmonica. */
  fit: Song;
  s: LessonState;
  /** Song seconds of every step at the lesson's speed. */
  times: number[];
  /** Timed mode: when the first beat falls (performance.now ms), null until Start. */
  t0: number | null;
  result: { acc: number; best: number; mastered: boolean; first: boolean } | null;
  /** The last judged note (for the lane's flash). */
  flash: { kind: "hit" | "miss"; at: number } | null;
}

interface Draft { title: string; list: SongList; notes: string; err: string }

export function createHarmonica(d: KgwHarmonicaDeps): KgwHarmonica {
  let ui: Ui | null = null;
  let mode: KgwHarmonicaMode = "listen";
  let list: SongList = "country";
  let picked: string | null = null;
  let lessonId: string | null = null;
  let wait = true;
  let speed = 1;
  let lesson: Lesson | null = null;
  let draft: Draft | null = null;
  let zoomed = false;
  let voice: HarpVoice | null = null;
  let player: HarpPlayer | null = null;
  /** The agent is playing: the song as listed, the songs still to come, and whether it is a lesson's phrase. */
  let agent: { song: Song; queue: string[]; phrase: boolean } | null = null;
  let agentToken = 0;
  let agentNote: HarpNote | null = null;
  /** The step of the agent's song sounding now (-1 before the first). */
  let agentStep = -1;
  /** Free play: the notes the user played (the last FREE_NOTES), and how many so far (the staff's key). */
  const freeSteps: SongStep[] = [];
  let freeCount = 0;
  let gapTimer = 0;
  /** The user's sounding notes by source ("k:q" for a key, "p" for the pointer), in press order. */
  const held = new Map<string, HarpNote>();
  let raf = 0;
  let returnTo: HTMLElement | null = null;
  const fits = new WeakMap<Song, Song | null>();

  // ---------------------------------------------------------------------------------------------- songs

  const allSongs = (): Song[] => [...SONGS, ...d.save().userSongs];
  const songById = (id: string | null): Song | null => (id === null ? null : allSongs().find((s) => s.id === id) ?? null);
  const listSongs = (l: SongList): Song[] => allSongs().filter((s) => s.list === l);
  function fitted(s: Song): Song | null {
    const had = fits.get(s);
    if (had !== undefined) return had;
    const f = fitSong(s)?.song ?? null;
    fits.set(s, f);
    return f;
  }
  const playable = (s: Song): boolean => fitted(s) !== null;

  // ---------------------------------------------------------------------------------------------- sound and holes

  function ensurePlayer(): { v: HarpVoice; p: HarpPlayer } {
    const v = voice ?? (voice = createHarpVoice());
    const p = player ?? (player = createHarpPlayer(v));
    return { v, p };
  }

  /** The note shown now: the user's latest held note, else the agent's. */
  function current(): HarpNote | null {
    let last: HarpNote | null = null;
    for (const n of held.values()) last = n;
    return last ?? agentNote;
  }

  function paintHoles(): void {
    const u = ui;
    if (!u) return;
    for (let h = 1; h <= HOLES; h++) {
      let lit: string | null = null;
      for (const n of held.values()) if (n.hole === h) lit = n.breath;
      if (!lit && agentNote?.hole === h) lit = agentNote.breath;
      const g = u.holes[h - 1];
      if (!g) continue;
      if (lit) { if (g.getAttribute("data-lit") !== lit) g.setAttribute("data-lit", lit); }
      else if (g.hasAttribute("data-lit")) g.removeAttribute("data-lit");
    }
  }

  function setAgentNote(n: HarpNote | null): void {
    agentNote = n;
    if (n) d.scene.harpNote(n, BREATH);
    else if (held.size === 0) d.scene.harpNote(null);
    paintHoles();
    paintStaff();
  }

  function noteOn(src: string, n: HarpNote): void {
    if (!ui || agent || held.has(src)) return;
    const { v } = ensurePlayer();
    held.set(src, n);
    v.noteOn(n, { velocity: BREATH });
    d.scene.harpNote(n, BREATH);
    paintHoles();
    if (mode === "lesson") judge(n);
    else if (mode === "play") {
      freeSteps.push({ midi: midiOf(n), beats: 1 });
      if (freeSteps.length > FREE_NOTES) freeSteps.shift();
      freeCount++;
      refreshFree();
    }
    paintStaff();
  }

  function noteOff(src: string): void {
    const n = held.get(src);
    if (!n) return;
    held.delete(src);
    let still = false;
    for (const m of held.values()) if (m.hole === n.hole && m.breath === n.breath) still = true;
    if (!still) voice?.noteOff(n);
    d.scene.harpNote(current(), BREATH);
    paintHoles();
    paintStaff();
  }

  function releaseAll(): void {
    if (held.size === 0) return;
    held.clear();
    voice?.allOff();
    d.scene.harpNote(agentNote, BREATH);
    paintHoles();
    paintStaff();
  }

  // ---------------------------------------------------------------------------------------------- the agent plays

  function stopAgent(): void {
    agentToken++;
    if (gapTimer) { window.clearTimeout(gapTimer); gapTimer = 0; }
    const was = agent !== null;
    agent = null;
    player?.stop();
    if (was || agentNote) setAgentNote(null);
  }

  /** The agent plays `song` (its opening phrase with `phrase`), then the songs of `queue` in order. */
  function agentPlay(song: Song, queue: readonly string[], phrase = false): void {
    stopAgent();
    releaseAll();
    const fit = fitted(song);
    if (!fit) return;
    const { p } = ensurePlayer();
    const token = agentToken;
    agent = { song, queue: [...queue], phrase };
    agentStep = -1;
    if (!phrase) picked = song.id;
    p.play(phrase ? phraseOf(fit) : fit, {
      onStep: (i, n) => { if (token === agentToken) { agentStep = i; setAgentNote(n); } },
      onEnd: () => {
        if (token !== agentToken) return;
        setAgentNote(null);
        const rest = agent?.queue ?? [];
        const next = rest.map(songById).find((s): s is Song => s !== null && playable(s)) ?? null;
        if (next) {
          const after = rest.slice(rest.indexOf(next.id) + 1);
          gapTimer = window.setTimeout(() => { gapTimer = 0; if (token === agentToken) agentPlay(next, after); }, NEXT_GAP_MS);
        } else agent = null;
        render();
      },
    });
    render();
  }

  /** The list's songs from `start` (the selected song, else the first), playable ones only. */
  function listFrom(l: SongList, startId: string | null): Song[] {
    const songs = listSongs(l).filter(playable);
    const at = startId ? songs.findIndex((s) => s.id === startId) : -1;
    return at > 0 ? songs.slice(at) : songs;
  }

  function playSelected(): void {
    const s = songById(picked);
    const first = s && s.list === list && playable(s) ? s : listFrom(list, null)[0];
    if (first) agentPlay(first, []);
  }

  function playAll(shuffle: boolean): void {
    const songs = shuffle ? shuffled(listFrom(list, null)) : listFrom(list, picked);
    const [first, ...rest] = songs;
    if (first) agentPlay(first, rest.map((s) => s.id));
  }

  function playNext(): void {
    const a = agent;
    if (a && !a.phrase && a.queue.length) {
      const next = a.queue.map(songById).find((s): s is Song => s !== null && playable(s));
      if (next) { agentPlay(next, a.queue.slice(a.queue.indexOf(next.id) + 1)); return; }
    }
    const from = songById(a?.song.id ?? picked);
    const songs = listSongs(from?.list ?? list).filter(playable);
    const at = from ? songs.findIndex((s) => s.id === from.id) : -1;
    const next = songs[(at + 1) % Math.max(1, songs.length)];
    if (next) agentPlay(next, []);
  }

  function zoomAway(): void {
    if (zoomed) return;
    zoomed = true;
    releaseAll();
    d.scene.faceCam("orbit");
    if (!agent || agent.phrase) playAll(false);
    render();
  }

  function zoomIn(): void {
    if (!zoomed) return;
    zoomed = false;
    d.scene.faceCam("face");
    render();
  }

  // ---------------------------------------------------------------------------------------------- lessons

  /** The index of the step the lesson expects now (rests skipped), steps.length when none is left. */
  function expectedIndex(l: Lesson): number {
    const steps = l.fit.steps;
    let i = Math.max(0, l.s.at);
    while (i < steps.length && (steps[i]?.midi ?? 0) === 0) i++;
    return i;
  }

  function expectedNote(l: Lesson): HarpNote | null {
    if (l.s.done) return null;
    const st = l.fit.steps[expectedIndex(l)];
    return st ? noteFor(st.midi) : null;
  }

  /** Notes (not rests) before step `i`: the step count, as accuracy() counts them. */
  function notesBefore(l: Lesson, i: number): number {
    let n = 0;
    for (let k = 0; k < i && k < l.fit.steps.length; k++) if ((l.fit.steps[k]?.midi ?? 0) > 0) n++;
    return n;
  }

  const totalNotes = (l: Lesson): number => notesBefore(l, l.fit.steps.length);

  function newLesson(song: Song | null): void {
    const fit = song ? fitted(song) : null;
    // scheduleOf gives one entry per step, rests included, in song seconds at the lesson's speed
    lesson = song && fit
      ? { song, fit, s: startLesson(fit), times: scheduleOf(fit, fit.bpm * speed).map((e) => e.at), t0: null, result: null, flash: null }
      : null;
  }

  function lessonSong(): Song | null {
    const s = songById(lessonId);
    if (s && playable(s)) return s;
    const first = songById(picked) ?? allSongs().find(playable) ?? null;
    lessonId = first?.id ?? null;
    return first;
  }

  const timedRunning = (): boolean => !!lesson && !wait && lesson.t0 !== null && !lesson.s.done;

  function apply(next: LessonState): void {
    const l = lesson;
    if (!l) return;
    const before = l.s.results.length;
    l.s = next;
    if (next.results.length > before) {
      const last = next.results[next.results.length - 1];
      if (last) l.flash = { kind: last, at: now() };
    }
    if (next.done) finish(l);
    else updateStats();
    paintStaff();
  }

  /** A note the user played, against the lesson. */
  function judge(n: HarpNote): void {
    const l = lesson;
    if (!l || l.s.done || l.result) return;
    if (wait) { apply(playNote(l.s, n)); return; }
    if (l.t0 === null) return;
    const i = expectedIndex(l);
    const at = l.times[i];
    if (at === undefined) return;
    const t = (now() - l.t0) / 1000;
    if (Math.abs(t - at) <= WINDOW_S / Math.sqrt(speed)) apply(playNote(l.s, n, { wait: false }));
  }

  function finish(l: Lesson): void {
    if (l.result) return;
    const acc = clamp01(accuracy(l.s));
    const r = recordRun(d.save(), l.song.id, acc);
    d.setSave(r.save);
    const mastered = acc >= MASTERY;
    l.result = { acc, best: r.save.best[l.song.id] ?? acc, mastered, first: r.firstMastery };
    l.t0 = null;
    render();
    if (mastered) d.onMastered(l.song, acc, r.firstMastery);
  }

  function liveAccuracy(l: Lesson): number | null {
    if (l.result) return l.result.acc;
    const passed = notesBefore(l, expectedIndex(l));
    if (passed === 0) return null;
    return clamp01((accuracy(l.s) * totalNotes(l)) / passed);
  }

  function statsHtml(l: Lesson): string {
    const total = totalNotes(l);
    const step = Math.min(total, notesBefore(l, expectedIndex(l)));
    const acc = liveAccuracy(l);
    const n = expectedNote(l);
    const cue = l.result ? "Done!"
      : agent ? "Listen..."
      : !wait && l.t0 === null ? "Press Start, then play each note as it reaches its hole."
      : n ? (wait ? `Play ${noteText(n)}.` : "Play each note as it reaches its hole.") : "";
    return `<span class="kgw-harp-stat" data-harp-step><b>${esc(`Step ${step} of ${total}`)}</b></span>
      <span class="kgw-harp-stat" data-harp-acc><b>${esc(`Accuracy ${acc === null ? "-" : pct0(acc)}`)}</b></span>
      <span class="kgw-harp-cue" title="${esc(cue)}">${esc(cue)}</span>`;
  }

  function updateStats(): void {
    const u = ui;
    const l = lesson;
    if (!u?.stats || !l) return;
    const html = statsHtml(l);
    if (u.statsHtml !== html) { u.statsHtml = html; u.stats.innerHTML = html; }
  }

  // ---------------------------------------------------------------------------------------------- the lane

  function paintLane(u: Ui): void {
    const l = mode === "lesson" ? lesson : null;
    const show = !!l && !l.result && !zoomed;
    if (u.lane.hidden === show) u.lane.hidden = !show;
    if (!l || !show) return;
    const t = l.t0 === null ? null : (now() - l.t0) / 1000;
    const first = expectedIndex(l);
    let k = 0;
    for (let i = first; i < l.fit.steps.length && k < LANE_NOTES; i++) {
      const st = l.fit.steps[i];
      const n = st && st.midi > 0 ? noteFor(st.midi) : null;
      if (!st || !n) continue;
      // wait mode (and a timed lesson before Start) stacks the next notes; a timed note glides down to its hole
      let y = 1 - k / LANE_NOTES;
      let vis = true;
      if (!wait && t !== null) {
        y = 1 - ((l.times[i] ?? 0) - t) / LEAD_S;
        vis = y >= 0;
        if (!d.motion) y = Math.ceil(clamp01(y) * LANE_STEPS) / LANE_STEPS;
      }
      const el = u.laneNotes[k];
      if (el) {
        const key = `${i}|${n.hole}|${n.breath}|${k === 0 && wait ? 1 : 0}`;
        if (u.laneKeys[k] !== key) {
          u.laneKeys[k] = key;
          el.dataset.breath = n.breath;
          el.classList.toggle("now", k === 0 && wait);
          el.innerHTML = `<b class="kgw-harp-arrow" aria-hidden="true">${arrowOf(n)}</b><span class="kgw-harp-key">${esc(keyOf(n))}</span><small class="kgw-harp-nname">${esc(noteName(st.midi))}</small>`;
          el.title = noteText(n);
          el.style.left = laneX(n.hole);
        }
        if (el.hidden === vis) el.hidden = !vis;
        const top = `${(clamp01(y) * 100).toFixed(2)}%`;
        if (el.style.top !== top) el.style.top = top;
      }
      k++;
    }
    for (; k < LANE_NOTES; k++) {
      const el = u.laneNotes[k];
      if (el && !el.hidden) { el.hidden = true; u.laneKeys[k] = ""; }
    }
    const f = l.flash && now() - l.flash.at < 260 ? l.flash.kind : "";
    if ((u.lane.dataset.flash ?? "") !== f) u.lane.dataset.flash = f;
  }

  /** What the sheet music shows: the agent's song (or its phrase) at the step sounding, a lesson's song at the note it
   *  expects, the free-play trail at its newest note, else the selected song from its start. `kind` names the song
   *  (a new one jumps into place, the same one slides), `rev` the trail's length so far; `glow` while a note sounds
   *  or is expected. */
  function staffModel(): { kind: string; rev: number; steps: readonly SongStep[]; x0: number; at: number; glow: boolean } {
    if (agent) {
      const fit = fitted(agent.song);
      if (fit) return { kind: `a:${agent.song.id}:${agent.phrase}`, rev: 0, steps: agent.phrase ? phraseOf(fit).steps : fit.steps, x0: STAFF_X0, at: agentStep, glow: agentNote !== null };
    }
    if (mode === "lesson" && lesson) {
      const at = lesson.result ? -1 : expectedIndex(lesson);
      return { kind: `l:${lesson.song.id}`, rev: 0, steps: lesson.fit.steps, x0: STAFF_X0, at, glow: at >= 0 };
    }
    if (mode === "play") {
      // the trail drops its oldest notes; its start moves on by a one-beat note's room (16 + 11 px) for each, so the
      // notes kept stay where they were drawn
      const x0 = STAFF_X0 + (freeCount - freeSteps.length) * 27;
      return { kind: "f", rev: freeCount, steps: freeSteps, x0, at: freeSteps.length - 1, glow: held.size > 0 };
    }
    const song = songById(picked) ?? listSongs(list).find(playable) ?? null;
    return { kind: `s:${song?.id ?? ""}`, rev: 0, steps: (song && fitted(song)?.steps) ?? [], x0: STAFF_X0, at: -1, glow: false };
  }

  function paintStaff(): void {
    const u = ui;
    if (!u || zoomed) return;
    const m = staffModel();
    const key = `${m.kind}|${m.rev}`;
    const jump = !u.staffKey.startsWith(`${m.kind}|`);
    if (u.staffKey !== key) {
      u.staffKey = key;
      const row = staffRow(m.steps, m.x0);
      u.staffRow.innerHTML = row.html;
      u.staffXs = row.xs;
      u.staffNotes = m.steps.map(() => null);
      for (const g of u.staffRow.querySelectorAll<SVGGElement>("[data-staff-i]")) u.staffNotes[Number(g.dataset.staffI)] = g;
      u.staffNow = -1;
    }
    const now = m.glow ? m.at : -1;
    if (u.staffNow !== now) {
      u.staffNotes[u.staffNow]?.classList.remove("now");
      u.staffNotes[now]?.classList.add("now");
      u.staffNow = now;
    }
    if (!u.staffW) u.staffW = u.staff.clientWidth;
    // the note being played at STAFF_FOCUS across; the song's start (the clef) no further in than 8%
    const w = u.staffW, x = u.staffXs[m.at];
    const tx = Math.min(0.08 * w, x === undefined ? 0.08 * w : STAFF_FOCUS * w - x);
    const tf = `translate(${tx.toFixed(1)}px, 0px)`;
    if (u.staffRow.style.transform !== tf) {
      u.staffRow.classList.toggle("jump", jump);
      u.staffRow.style.transform = tf;
    }
  }

  function frame(): void {
    raf = 0;
    if (!ui) return;
    const l = lesson;
    if (mode === "lesson" && l && !wait && l.t0 !== null && !l.s.done && !l.result) {
      const t = (now() - l.t0) / 1000;
      // the expected note passed unplayed
      for (let guard = 0; guard < 64 && !l.s.done; guard++) {
        const at = l.times[expectedIndex(l)];
        if (at === undefined || t <= at + WINDOW_S / Math.sqrt(speed)) break;
        apply(timeout(l.s));
      }
    }
    if (ui) paintLane(ui);
    schedule();
  }

  function schedule(): void {
    if (!raf && ui && typeof requestAnimationFrame === "function") raf = requestAnimationFrame(frame);
  }

  // ---------------------------------------------------------------------------------------------- the DOM

  function build(): Ui {
    const panel = document.createElement("section");
    panel.className = "kgw-harp";
    panel.tabIndex = -1;
    panel.dataset.harp = "";
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-modal", "false");
    panel.setAttribute("aria-label", "Harmonica");
    panel.innerHTML = `
      <header class="kgw-harp-h">
        <span class="kgw-harp-mark" aria-hidden="true"></span>
        <b class="kgw-harp-title" title="Harmonica">Harmonica</b>
        <span class="kgw-harp-sub" data-harp-sub></span>
        <button type="button" class="viz-panel-btn" data-harp-act="close" aria-label="Put the harmonica away" title="Put the harmonica away (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-harp-tabs" role="tablist" aria-label="Harmonica" data-harp-tabs></div>
      <div class="kgw-harp-grid" data-harp-grid>
        <div class="kgw-harp-pane" data-harp-pane></div>
        <div class="kgw-harp-stage">
          <div class="kgw-harp-lane" data-harp-lane aria-hidden="true" hidden>
            ${Array.from({ length: LANE_NOTES }, () => `<div class="kgw-harp-note" data-harp-note hidden></div>`).join("")}
          </div>
          ${harpSvg()}
          <div class="kgw-harp-staff" data-harp-staff aria-hidden="true">
            <svg class="kgw-harp-staff-svg" height="${STAFF_H}">
              ${[0, 2, 4, 6, 8].map((st) => `<line class="kgw-harp-sline" x1="0" x2="100%" y1="${STAFF_E4 - st * STAFF_HALF}" y2="${STAFF_E4 - st * STAFF_HALF}"/>`).join("")}
              <g class="kgw-harp-staff-row" data-harp-staff-row></g>
            </svg>
          </div>
          <p class="kgw-harp-keys" title="${esc(KEYS_HINT)}">${esc(KEYS_HINT)}</p>
        </div>
      </div>
      <div class="kgw-harp-mini" data-harp-mini hidden></div>`;
    d.stage.append(panel);
    const q = <E extends Element>(sel: string): E => {
      const el = panel.querySelector<E>(sel);
      if (!el) throw new Error(`kgw_harmonica_ui: missing ${sel}`);
      return el;
    };
    const svg = q<SVGSVGElement>("[data-harp-svg]");
    const staff = q<HTMLElement>("[data-harp-staff]");
    const made: Ui = {
      panel,
      sub: q("[data-harp-sub]"),
      tabs: q("[data-harp-tabs]"),
      grid: q("[data-harp-grid]"),
      pane: q("[data-harp-pane]"),
      lane: q("[data-harp-lane]"),
      laneNotes: [...panel.querySelectorAll<HTMLElement>("[data-harp-note]")],
      laneKeys: Array.from({ length: LANE_NOTES }, () => ""),
      svg,
      holes: [...svg.querySelectorAll<SVGGElement>("[data-harp-hole]")],
      mini: q("[data-harp-mini]"),
      stats: null,
      statsHtml: "",
      staff,
      staffRow: q<SVGGElement>("[data-harp-staff-row]"),
      staffKey: "",
      staffNotes: [],
      staffXs: [],
      staffNow: -1,
      staffW: 0,
      resize: null,
    };
    // a new width puts the note being played back at its place
    if (typeof ResizeObserver === "function") {
      made.resize = new ResizeObserver(() => { if (ui !== made) return; made.staffW = staff.clientWidth; paintStaff(); });
      made.resize.observe(staff);
    }
    return made;
  }

  function tabsHtml(): string {
    const tab = (m: KgwHarmonicaMode, label: string): string =>
      `<button type="button" class="kgw-harp-tab" role="tab" aria-selected="${mode === m}" data-harp-act="tab:${m}" data-harp-tab="${m}" title="${esc(label)}"><span>${esc(label)}</span></button>`;
    return `${tab("listen", "Listen")}${tab("play", "Play")}${tab("lesson", "Lessons")}`;
  }

  function songRow(s: Song): string {
    const on = (agent && !agent.phrase ? agent.song.id : picked) === s.id;
    const ok = playable(s);
    const mastered = d.save().mastered.includes(s.id);
    const credit = s.user ? "Your song" : s.credit;
    const tip = ok ? `${s.title}, ${credit}` : `${s.title}: out of the harmonica's range`;
    return `<li><button type="button" class="kgw-harp-song" data-harp-act="song" data-harp-song="${esc(s.id)}" aria-current="${on}"${ok ? "" : " disabled"} title="${esc(tip)}">
      <b class="kgw-harp-song-t">${esc(s.title)}</b>
      ${mastered ? `<span class="kgw-harp-badge" title="Mastered">Mastered</span>` : ""}
      <span class="kgw-harp-song-c">${esc(credit)}</span>
    </button></li>`;
  }

  function listenHtml(): string {
    const playing = agent !== null && !agent.phrase;
    const songs = listSongs(list);
    return `
      <div class="kgw-harp-row" role="radiogroup" aria-label="Song list">${LISTS.map((l) => chip(`list:${l.id}`, l.label, list === l.id)).join("")}</div>
      <div class="kgw-harp-row kgw-harp-acts">
        ${btn("play", "Play", { primary: true, ic: "play", title: "The agent plays the selected song" })}
        ${btn("stop", "Stop", { ic: "square", disabled: !playing })}
        ${btn("next", "Next", { ic: "chevron", title: "Play the next song" })}
        ${btn("shuffle", "Shuffle", { ic: "refresh", title: "Play this list in a random order" })}
        ${btn("all", "Play all", { title: "Play this list from the selected song" })}
        ${btn("zoom-away", "Zoom away", { ic: "zoom", pressed: false, title: "The camera circles the fire while the agent plays" })}
      </div>
      <ul class="kgw-harp-songs" data-harp-songs aria-label="${esc(LISTS.find((l) => l.id === list)?.label ?? "")}">${songs.map(songRow).join("")}</ul>`;
  }

  function playHtml(): string {
    const n = current();
    const last = n ? `Playing ${noteText(n)}` : "Blow on the number row, draw on the letter row, or click a hole: the top half blows, the bottom half draws.";
    return `<p class="kgw-harp-line" data-harp-free title="${esc(last)}">${esc(last)}</p>
      <p class="kgw-harp-help">Hold a key or keep the pointer down to hold a note. Try 4, 5, 6 blow and then R, T, Y draw for a scale.</p>`;
  }

  function addHtml(dr: Draft): string {
    const full = d.save().userSongs.length >= USER_SONGS_MAX;
    return `<div class="kgw-harp-add" data-harp-add>
      <p class="kgw-harp-help" title="${esc(NOTATION_HELP)}">${esc(NOTATION_HELP)}</p>
      <div class="kgw-harp-row">
        <label class="kgw-harp-field"><span>Title</span><input class="kgw-harp-in" data-harp-add-title maxlength="60" value="${esc(dr.title)}" placeholder="My tune"></label>
        <label class="kgw-harp-field"><span>List</span><select class="kgw-harp-in" data-harp-add-list>${LISTS.map((l) => `<option value="${l.id}"${dr.list === l.id ? " selected" : ""}>${esc(l.label)}</option>`).join("")}</select></label>
      </div>
      <label class="kgw-harp-field wide"><span>Notes</span><textarea class="kgw-harp-in" data-harp-add-notes rows="2" spellcheck="false" placeholder="C4/1 E4/0.5 G4/0.5 R/1">${esc(dr.notes)}</textarea></label>
      <p class="kgw-harp-err" data-harp-add-err role="alert"${dr.err ? "" : " hidden"}>${esc(dr.err)}</p>
      <div class="kgw-harp-row">
        ${btn("add-save", "Save", { primary: true, disabled: full, title: full ? `You can keep up to ${USER_SONGS_MAX} songs.` : "Save the song" })}
        ${btn("add-cancel", "Cancel")}
      </div>
    </div>`;
  }

  function resultHtml(l: Lesson, r: NonNullable<Lesson["result"]>): string {
    const head = r.mastered ? (r.first ? "Mastered!" : "Mastered again!") : "Song done";
    const line = r.mastered ? `You played ${l.song.title} with ${pct0(r.acc)} of the notes right, in order.`
      : `Reach ${pct0(MASTERY)} to master it. Try Wait mode, or a slower speed.`;
    return `<div class="kgw-harp-result${r.mastered ? " good" : ""}" data-harp-result role="status" aria-live="polite">
      <b class="kgw-harp-result-h">${esc(head)}</b>
      <div class="kgw-harp-row">
        <span class="kgw-harp-stat"><b>${esc(`Accuracy ${pct0(r.acc)}`)}</b></span>
        <span class="kgw-harp-stat"><b>${esc(`Best ${pct0(r.best)}`)}</b></span>
      </div>
      <p class="kgw-harp-help" title="${esc(line)}">${esc(line)}</p>
      <div class="kgw-harp-row">${btn("again", "Try again", { primary: true })}${btn("next-song", "Next song", { ic: "chevron" })}</div>
    </div>`;
  }

  function lessonHtml(): string {
    const song = lessonSong();
    if (song && (!lesson || lesson.song.id !== song.id)) newLesson(song);
    const l = lesson;
    const options = LISTS.map((g) => {
      const songs = listSongs(g.id).filter(playable);
      return songs.length ? `<optgroup label="${esc(g.label)}">${songs.map((s) => `<option value="${esc(s.id)}"${s.id === lessonId ? " selected" : ""}>${esc(s.title)}</option>`).join("")}</optgroup>` : "";
    }).join("");
    const running = timedRunning();
    const start = wait ? btn("restart", "Restart", { disabled: !l, title: "Start the song over" })
      : running ? btn("stop-lesson", "Stop", { ic: "square" })
      : btn("start", "Start", { primary: true, ic: "play", disabled: !l || !!agent });
    return `
      <label class="kgw-harp-field wide"><span>Song</span><select class="kgw-harp-in" data-harp-lesson-song${running ? " disabled" : ""}>${options}</select></label>
      <div class="kgw-harp-row">
        <span class="kgw-harp-group" role="radiogroup" aria-label="Mode">${chip("mode:wait", "Wait", wait, { title: "The song waits for each right note" })}${chip("mode:timed", "Timed", !wait, { title: "The notes keep the song's time" })}</span>
        <span class="kgw-harp-group" role="radiogroup" aria-label="Speed">${SPEEDS.map((sp) => chip(`speed:${sp}`, `${sp}x`, speed === sp, { disabled: wait || running, title: wait ? "Speed is for Timed mode" : `${sp}x speed` })).join("")}</span>
      </div>
      <div class="kgw-harp-row kgw-harp-acts">
        ${btn("listen-first", agent?.phrase ? "Stop listening" : "Listen first", { ic: agent?.phrase ? "square" : "headphones", disabled: !l || running, title: "The agent plays the opening phrase" })}
        ${start}
        ${draft ? "" : btn("add", "Add your own song", { ic: "plus" })}
      </div>
      ${l?.result ? resultHtml(l, l.result) : `<div class="kgw-harp-stats" data-harp-stats aria-live="polite">${l ? statsHtml(l) : ""}</div>`}
      ${draft ? addHtml(draft) : ""}`;
  }

  function miniHtml(): string {
    const a = agent && !agent.phrase ? agent.song : null;
    const title = a ? a.title : "Not playing";
    return `<span class="kgw-harp-mark" aria-hidden="true"></span>
      <b class="kgw-harp-mini-t" data-harp-mini-title title="${esc(title)}">${esc(title)}</b>
      ${a ? btn("stop", "Stop", { ic: "square" }) : btn("all", "Play all", { ic: "play" })}
      ${btn("zoom-in", "Zoom in", { ic: "zoom", primary: true, title: "Back to the agent's face" })}`;
  }

  function subText(): string {
    if (agent && !agent.phrase) return `Playing ${agent.song.title}`;
    if (mode === "lesson" && lesson) return `Lesson: ${lesson.song.title}`;
    return mode === "play" ? "Play it yourself" : "By the campfire";
  }

  /** Repaint the panel (on a discrete change; the lane repaints every frame). */
  function render(): void {
    const u = ui;
    if (!u) return;
    const focused = document.activeElement instanceof HTMLElement && u.panel.contains(document.activeElement) ? document.activeElement : null;
    const focusAct = focused?.dataset.harpAct ?? null;
    const focusSong = focused?.dataset.harpSong ?? null;
    // a field being typed in is never rebuilt under the cursor
    const focusField = focused instanceof HTMLInputElement || focused instanceof HTMLTextAreaElement ? focused : null;
    const focusLessonSong = !!focused?.matches("[data-harp-lesson-song]");
    u.panel.classList.toggle("mini", zoomed);
    u.panel.classList.toggle("still", !d.motion);
    u.panel.dataset.mode = mode;
    if (u.grid.hidden !== zoomed) u.grid.hidden = zoomed;
    if (u.tabs.hidden !== zoomed) u.tabs.hidden = zoomed;
    if (u.mini.hidden === zoomed) u.mini.hidden = !zoomed;
    const sub = subText();
    if (u.sub.textContent !== sub) { u.sub.textContent = sub; u.sub.title = sub; }
    if (zoomed) {
      u.mini.innerHTML = miniHtml();
      u.stats = null;
    } else {
      u.tabs.innerHTML = tabsHtml();
      if (!(focusField && u.pane.contains(focusField))) {
        u.pane.innerHTML = mode === "listen" ? listenHtml() : mode === "play" ? playHtml() : lessonHtml();
        u.statsHtml = "";
      }
      u.stats = u.pane.querySelector<HTMLElement>("[data-harp-stats]");
    }
    paintHoles();
    paintLane(u);
    paintStaff();
    if (focused && !focused.isConnected) {
      const root = zoomed ? u.mini : u.panel;
      const lessonSel = focusLessonSong ? root.querySelector<HTMLElement>("[data-harp-lesson-song]") : null;
      const el = lessonSel
        ?? (focusSong !== null ? [...root.querySelectorAll<HTMLElement>("[data-harp-song]")].find((b) => b.dataset.harpSong === focusSong) : undefined)
        ?? (focusAct !== null ? [...root.querySelectorAll<HTMLElement>("[data-harp-act]")].find((b) => b.dataset.harpAct === focusAct && !(b instanceof HTMLButtonElement && b.disabled)) : undefined)
        ?? u.panel;
      el.focus({ preventScroll: true });
    }
  }

  // ---------------------------------------------------------------------------------------------- actions

  function setMode(m: KgwHarmonicaMode): void {
    if (m === mode) return;
    stopAgent();
    releaseAll();
    if (lesson) newLesson(lesson.song);
    mode = m;
    render();
  }

  function saveDraft(): void {
    const dr = draft;
    if (!dr) return;
    const s = d.save();
    if (s.userSongs.length >= USER_SONGS_MAX) { dr.err = `You can keep up to ${USER_SONGS_MAX} songs.`; render(); return; }
    const title = dr.title.trim();
    if (!title) { dr.err = "Give the song a title."; render(); return; }
    const parsed = parseSong(dr.notes, { title, list: dr.list });
    if ("error" in parsed) { dr.err = parsed.error; render(); return; }
    if (!fitSong(parsed)) { dr.err = "Some notes are out of the harmonica's range, even moved up or down."; render(); return; }
    // parseSong names the id after the title; a second song with the same title gets "-2", "-3"...
    const taken = new Set(allSongs().map((x) => x.id));
    let id = parsed.id;
    for (let k = 2; taken.has(id); k++) id = `${parsed.id}-${k}`;
    const song: Song = { ...parsed, id };
    d.setSave({ ...s, userSongs: [...s.userSongs, song] });
    draft = null;
    lessonId = song.id;
    list = song.list;
    newLesson(song);
    render();
  }

  function act(a: string, el: HTMLElement): void {
    const [verb, arg] = a.split(":");
    switch (verb) {
      case "close": close(); return;
      case "tab": if (arg === "listen" || arg === "play" || arg === "lesson") setMode(arg); return;
      case "list": if (arg === "country" || arg === "pop") { list = arg; render(); } return;
      case "song": {
        // a click selects the song; a click on the selected song plays it
        const id = el.dataset.harpSong ?? null;
        const s = songById(id);
        if (s && id === picked && agent?.song.id !== id) { agentPlay(s, []); return; }
        picked = id;
        render();
        return;
      }
      case "play": playSelected(); return;
      case "stop": stopAgent(); render(); return;
      case "next": playNext(); return;
      case "shuffle": playAll(true); return;
      case "all": playAll(false); return;
      case "zoom-away": zoomAway(); return;
      case "zoom-in": zoomIn(); return;
      case "mode":
        wait = arg !== "timed";
        stopAgent();
        if (lesson) newLesson(lesson.song);
        render();
        return;
      case "speed": {
        const sp = Number(arg);
        if (SPEEDS.includes(sp)) { speed = sp; if (lesson) newLesson(lesson.song); render(); }
        return;
      }
      case "listen-first": {
        if (agent?.phrase) { stopAgent(); render(); return; }
        const l = lesson;
        if (l) { newLesson(l.song); agentPlay(l.song, [], true); }
        return;
      }
      case "start": {
        stopAgent();
        const l = lesson;
        if (!l) return;
        newLesson(l.song);
        if (lesson) lesson.t0 = now() + LEADIN_MS;
        render();
        return;
      }
      case "stop-lesson":
      case "restart":
      case "again":
        stopAgent();
        if (lesson) newLesson(lesson.song);
        render();
        return;
      case "next-song": {
        const songs = allSongs().filter(playable);
        const at = songs.findIndex((s) => s.id === lessonId);
        const next = songs[(at + 1) % Math.max(1, songs.length)];
        lessonId = next?.id ?? null;
        newLesson(next ?? null);
        render();
        return;
      }
      case "add": draft = { title: "", list, notes: "", err: "" }; render(); return;
      case "add-cancel": draft = null; render(); return;
      case "add-save": saveDraft(); return;
      default: return;
    }
  }

  // ---------------------------------------------------------------------------------------------- input

  function onKey(e: KeyboardEvent): void {
    if (!ui || zoomed || typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
    const key = e.key.length === 1 ? e.key.toLowerCase() : "";
    const n = key ? keyNote(key) : null;
    if (!n) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.type === "keyup") noteOff(`k:${key}`);
    else if (!e.repeat) noteOn(`k:${key}`, n);
  }

  function wire(u: Ui): void {
    u.panel.addEventListener("click", (e) => {
      const t = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-harp-act]") : null;
      if (!t || ui !== u || (t instanceof HTMLButtonElement && t.disabled)) return;
      act(t.dataset.harpAct ?? "", t);
    });
    u.panel.addEventListener("change", (e) => {
      const t = e.target;
      if (t instanceof HTMLSelectElement && t.matches("[data-harp-lesson-song]")) {
        stopAgent();
        lessonId = t.value;
        newLesson(songById(lessonId));
        render();
      }
    });
    u.panel.addEventListener("input", (e) => {
      const t = e.target;
      const dr = draft;
      if (!dr || !(t instanceof HTMLElement)) return;
      if (t instanceof HTMLInputElement && t.matches("[data-harp-add-title]")) dr.title = t.value;
      else if (t instanceof HTMLTextAreaElement && t.matches("[data-harp-add-notes]")) dr.notes = t.value;
      else if (t instanceof HTMLSelectElement && t.matches("[data-harp-add-list]")) dr.list = t.value === "pop" ? "pop" : "country";
      if (dr.err) {
        dr.err = "";
        const err = u.pane.querySelector<HTMLElement>("[data-harp-add-err]");
        if (err) err.hidden = true;
      }
    });
    // a hole: the top half blows, the bottom half draws; held while the pointer is down
    u.svg.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 || !(e.target instanceof Element)) return;
      const hit = e.target.closest("[data-harp-hit]");
      const g = e.target.closest("[data-harp-hole]");
      const hole = Number(g?.getAttribute("data-harp-hole"));
      const breath = hit?.getAttribute("data-harp-hit");
      if (!hit || !Number.isInteger(hole) || hole < 1 || hole > HOLES || (breath !== "blow" && breath !== "draw")) return;
      e.preventDefault();
      u.svg.setPointerCapture(e.pointerId);
      noteOff("p");
      noteOn("p", { hole, breath });
    });
    const up = (e: PointerEvent): void => {
      if (u.svg.hasPointerCapture(e.pointerId)) u.svg.releasePointerCapture(e.pointerId);
      noteOff("p");
    };
    u.svg.addEventListener("pointerup", up);
    u.svg.addEventListener("pointercancel", up);
    u.svg.addEventListener("lostpointercapture", () => noteOff("p"));
  }

  /** The Play tab's line names the note playing (without rebuilding the pane). */
  function refreshFree(): void {
    const el = ui?.pane.querySelector<HTMLElement>("[data-harp-free]");
    const n = current();
    if (!el || !n) return;
    const v = `Playing ${noteText(n)}`;
    if (el.textContent !== v) { el.textContent = v; el.title = v; }
  }

  // ---------------------------------------------------------------------------------------------- open, close

  /** The page went out of sight (another tab, a minimized window): the agent stops and held notes let go. Hidden
   *  pages run their timers about once a minute, so a song left playing would trickle out a few notes at a time
   *  for as long as the tab stays open. A timed lesson starts over. */
  function onVisibility(): void {
    if (!ui || document.visibilityState !== "hidden") return;
    const was = agent !== null || held.size > 0 || timedRunning();
    stopAgent();
    releaseAll();
    if (timedRunning() && lesson) newLesson(lesson.song);
    if (was) render();
  }

  function open(): void {
    if (ui) { ui.panel.focus({ preventScroll: true }); return; }
    mode = "listen";
    zoomed = false;
    draft = null;
    lesson = null;
    held.clear();
    agentNote = null;
    freeSteps.length = 0;
    freeCount = 0;
    const a = document.activeElement;
    returnTo = a instanceof HTMLElement ? a : null;
    ui = build();
    wire(ui);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("keyup", onKey, true);
    window.addEventListener("blur", releaseAll);
    document.addEventListener("visibilitychange", onVisibility);
    render();
    ui.panel.focus({ preventScroll: true });
    schedule();
  }

  function close(): void {
    const u = ui;
    if (!u) return;
    stopAgent();
    releaseAll();
    voice?.allOff();
    ui = null;
    u.resize?.disconnect();
    if (raf && typeof cancelAnimationFrame === "function") cancelAnimationFrame(raf);
    raf = 0;
    window.removeEventListener("keydown", onKey, true);
    window.removeEventListener("keyup", onKey, true);
    window.removeEventListener("blur", releaseAll);
    document.removeEventListener("visibilitychange", onVisibility);
    const had = u.panel.contains(document.activeElement);
    u.panel.remove();
    lesson = null;
    draft = null;
    zoomed = false;
    d.scene.harpNote(null);
    if (had && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
    returnTo = null;
    d.onClose();
  }

  return {
    open,
    close,
    isOpen: () => ui !== null,
    escape() {
      if (!ui) return false;
      if (agent) { stopAgent(); render(); return true; }
      if (timedRunning() && lesson) { newLesson(lesson.song); render(); return true; }
      if (draft) { draft = null; render(); return true; }
      close();
      return true;
    },
    probe() {
      const on = ui !== null;
      const l = on && mode === "lesson" ? lesson : null;
      const total = l ? totalNotes(l) : 0;
      return {
        open: on,
        mode: on ? mode : null,
        song: !on ? null : mode === "lesson" ? lesson?.song.id ?? null : agent && !agent.phrase ? agent.song.id : picked,
        playing: on && (agent !== null || timedRunning()),
        accuracy: l ? liveAccuracy(l) : null,
        step: l ? Math.min(total, notesBefore(l, expectedIndex(l))) : 0,
        total,
        result: l?.result?.acc ?? null,
        zoomedAway: on && zoomed,
        next: l && !l.result ? expectedNote(l) : null,
        hole: on ? current()?.hole ?? null : null,
        staff: ui ? { notes: ui.staffNotes.filter((g) => g !== null).length, at: staffModel().at, glow: ui.staffNow >= 0 ? ui.staffNow : null } : { notes: 0, at: -1, glow: null },
      };
    },
  };
}
