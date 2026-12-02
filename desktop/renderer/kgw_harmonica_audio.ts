// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_harmonica_audio.ts - P-WORLDS.KG12 (ADR-0717): the harmonica's voice and the agent's player,
// synthesized with WebAudio on the world's shared context (kgw_sound.ts). A note is a reed: two slightly detuned pulse
// oscillators (odd harmonics first, a little of the even), a band-passed breath noise mixed low, and a formant
// band-pass (blow brighter than draw), with a soft attack, a short release and a vibrato that grows on held notes.
// The player schedules a song ahead on the audio clock (a short lookahead refilled by a timer), calls back as each
// step sounds, swings the off-beat eighths a little and slides up into long notes. `scheduleOf` is the pure timing.
// With no AudioContext the voice is silent and the player keeps time on the page clock.

import { fitSong, midiOf, midiToHz, noteFor, type HarpNote, type Song } from "./kgw_harmonica.ts";
import { soundContext } from "./kgw_sound.ts";

type Shared = { ctx: AudioContext; out: GainNode };

/** The voice. `at` (audio clock seconds) lets a player schedule ahead; live play leaves it out (now). */
export interface HarpVoice {
  noteOn(n: HarpNote, o?: { velocity?: number; at?: number; slide?: number; vibrato?: number }): void;
  noteOff(n: HarpNote, o?: { at?: number }): void;
  allOff(): void;
}

export interface HarpPlayer {
  /** `onStep(i, n, at)` fires as step i of `song` sounds (n null for rests and unplayable notes; `at` seconds since
   *  the song started); `tempo` multiplies the song's bpm; `swing` 0 straight .. 1 triplet feel. */
  play(song: Song, o?: { onStep?(i: number, n: HarpNote | null, at: number): void; onEnd?(): void; swing?: number; tempo?: number }): void;
  stop(): void;
  playing(): boolean;
  /** Notes of the last song that no hole could play (skipped, never thrown). */
  skipped(): number;
}

const ATTACK = 0.032; // s
const RELEASE = 0.08; // s, to about -30 dB
const VIB_DELAY = 0.25; // s of a held note before the vibrato starts
const VIB_GROW = 0.6; // s for the vibrato to reach its depth
const VIB_CENTS = 14;
const VIB_TREMOLO = 0.12;
const MAX_VOICES = 3;
const LOOKAHEAD = 0.1; // s
const TICK_MS = 25;
const LEAD_IN = 0.08; // s from play() to the first note
const AGENT_SWING = 0.15;
const SEMITONE_DOWN = Math.pow(2, -1 / 12);

// ------------------------------------------------------------------------------------------------ timing (pure)

/** Each step's start and length in seconds at `bpm` (rests kept, midi 0). Swing moves every off-beat eighth later:
 *  within a beat, the first half stretches to 0.5 + swing / 6 of it (swing 1 = a 2:1 triplet feel) and the second half
 *  shrinks to match, so notes on the beat never move and the song keeps its length. */
export function scheduleOf(song: Song, bpm: number, swing = 0): { at: number; dur: number; midi: number }[] {
  const spb = 60 / (Number.isFinite(bpm) && bpm > 0 ? bpm : 120);
  const s = Number.isFinite(swing) ? Math.min(1, Math.max(0, swing)) : 0;
  const mid = 0.5 + s / 6;
  const warp = (p: number): number => {
    const i = Math.floor(p);
    const f = p - i;
    return i + (f < 0.5 ? f * 2 * mid : mid + (f - 0.5) * 2 * (1 - mid));
  };
  const out: { at: number; dur: number; midi: number }[] = [];
  let pos = 0;
  for (const step of song.steps) {
    const beats = Number.isFinite(step.beats) && step.beats > 0 ? step.beats : 0;
    const a = warp(pos);
    const b = warp(pos + beats);
    out.push({ at: a * spb, dur: (b - a) * spb, midi: step.midi });
    pos += beats;
  }
  return out;
}

// ------------------------------------------------------------------------------------------------ the reed voice

interface Rig { ctx: AudioContext; bus: GainNode; blow: PeriodicWave; draw: PeriodicWave; noise: AudioBuffer }
let rig: Rig | null = null;

/** A pulse of duty `width` as a cosine series (width 0.5 is a square: odd harmonics only), rolled off past `roll`. */
function pulseWave(ctx: AudioContext, width: number, roll: number): PeriodicWave {
  const real: number[] = [0];
  const imag: number[] = [0];
  for (let k = 1; k <= 32; k++) {
    real.push(Math.sin(k * Math.PI * width) / k / (1 + (k / roll) * (k / roll)));
    imag.push(0);
  }
  return ctx.createPeriodicWave(real, imag);
}

/** The harmonica's shared nodes on this context (rebuilt when the world reopens with a new context). */
function rigFor(a: Shared): Rig {
  if (rig && rig.ctx === a.ctx) return rig;
  const comp = a.ctx.createDynamicsCompressor();
  comp.threshold.value = -14;
  comp.ratio.value = 3;
  comp.attack.value = 0.005;
  comp.release.value = 0.15;
  comp.connect(a.out);
  const bus = a.ctx.createGain();
  bus.gain.value = 0.9;
  bus.connect(comp);
  const noise = a.ctx.createBuffer(1, a.ctx.sampleRate, a.ctx.sampleRate);
  const d = noise.getChannelData(0);
  for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
  rig = { ctx: a.ctx, bus, blow: pulseWave(a.ctx, 0.38, 14), draw: pulseWave(a.ctx, 0.45, 9), noise };
  return rig;
}

interface Live { ctx: AudioContext; start: number; end: number | null; amp: GainNode; srcs: AudioScheduledSourceNode[] }

/** Build and start one reed note at `at`; it sustains until released. */
function sound(a: Shared, r: Rig, n: HarpNote, at: number, vel: number, slide: number, vib: number): Live {
  const { ctx } = a;
  const blow = n.breath === "blow";
  const f = midiToHz(midiOf(n));
  const level = 0.2 * vel;

  const amp = ctx.createGain();
  amp.gain.setValueAtTime(0, at);
  amp.gain.linearRampToValueAtTime(level, at + ATTACK);
  amp.gain.setTargetAtTime(level * 0.82, at + ATTACK, 0.18);
  amp.connect(r.bus);

  // the vibrato: one LFO on the reeds' pitch (cents) and the level (a throat tremolo), both silent for VIB_DELAY
  const lfo = ctx.createOscillator();
  lfo.frequency.value = 5.3 + Math.random() * 0.5;
  const pitchDepth = ctx.createGain();
  pitchDepth.gain.setValueAtTime(0, at);
  pitchDepth.gain.setValueAtTime(0, at + VIB_DELAY);
  pitchDepth.gain.linearRampToValueAtTime(VIB_CENTS * vib, at + VIB_DELAY + VIB_GROW);
  const tremDepth = ctx.createGain();
  tremDepth.gain.setValueAtTime(0, at);
  tremDepth.gain.setValueAtTime(0, at + VIB_DELAY);
  tremDepth.gain.linearRampToValueAtTime(VIB_TREMOLO * vib, at + VIB_DELAY + VIB_GROW);
  lfo.connect(pitchDepth);
  lfo.connect(tremDepth);
  const trem = ctx.createGain();
  trem.gain.value = 1;
  tremDepth.connect(trem.gain);
  trem.connect(amp);

  // the tone: reeds -> a gentle low-pass -> the formant band-pass beside a dry path
  const tone = ctx.createGain();
  tone.gain.value = 0.5;
  const lp = ctx.createBiquadFilter();
  lp.type = "lowpass";
  lp.frequency.value = Math.min(11000, (blow ? 4200 : 3200) + f * 1.5);
  lp.Q.value = 0.5;
  const formant = ctx.createBiquadFilter();
  formant.type = "bandpass";
  formant.frequency.value = blow ? 1500 : 1250;
  formant.Q.value = 1.8;
  const formantGain = ctx.createGain();
  formantGain.gain.value = blow ? 1.1 : 0.9;
  const dry = ctx.createGain();
  dry.gain.value = blow ? 0.5 : 0.55;
  tone.connect(lp);
  lp.connect(formant).connect(formantGain).connect(trem);
  lp.connect(dry).connect(trem);

  const srcs: AudioScheduledSourceNode[] = [];
  const reeds: readonly [number, number][] = [[-5, 0.55], [6, 0.45]];
  for (const [cents, lvl] of reeds) {
    const o = ctx.createOscillator();
    o.setPeriodicWave(blow ? r.blow : r.draw);
    o.detune.value = cents; // the LFO adds to this
    if (slide > 0) {
      o.frequency.setValueAtTime(f * SEMITONE_DOWN, at);
      o.frequency.exponentialRampToValueAtTime(f, at + slide);
    } else {
      o.frequency.setValueAtTime(f, at);
    }
    pitchDepth.connect(o.detune);
    const g = ctx.createGain();
    g.gain.value = lvl;
    o.connect(g).connect(tone);
    srcs.push(o);
  }

  // the breath: band-passed noise, a puff at the attack settling low
  const ns = ctx.createBufferSource();
  ns.buffer = r.noise;
  ns.loop = true;
  const nbp = ctx.createBiquadFilter();
  nbp.type = "bandpass";
  nbp.frequency.value = blow ? 2600 : 2000;
  nbp.Q.value = 0.9;
  const ng = ctx.createGain();
  ng.gain.setValueAtTime(0.12, at);
  ng.gain.setTargetAtTime(0.04, at + 0.02, 0.06);
  ns.connect(nbp).connect(ng).connect(amp);

  for (const s of srcs) s.start(at);
  lfo.start(at);
  ns.start(at, Math.random() * 0.9);
  srcs.push(lfo, ns);
  return { ctx, start: at, end: null, amp, srcs };
}

/** Release a note at `t` (never before now): hold its level and let it fall away over RELEASE. A note that has not
 *  started yet and is released at or before its start never sounds. */
function release(v: Live, t: number): void {
  try {
    const now = v.ctx.currentTime;
    const tr = Math.max(t, now);
    if (v.end !== null && v.end <= tr) return;
    if (v.start > now && tr <= v.start) {
      for (const s of v.srcs) s.stop();
      v.end = now;
      return;
    }
    const g = v.amp.gain;
    if (typeof g.cancelAndHoldAtTime === "function") g.cancelAndHoldAtTime(tr);
    else g.cancelScheduledValues(tr);
    g.setTargetAtTime(0, tr, RELEASE / 3.5);
    for (const s of v.srcs) s.stop(tr + RELEASE * 3);
    v.end = tr;
  } catch {
    // a closed context: the note is already gone
  }
}

/** A reed voice: one note per held hole and breath, at most MAX_VOICES at once (the oldest gives way). */
export function createHarpVoice(): HarpVoice {
  const held = new Map<string, Live>();
  const live = new Set<Live>();
  return {
    noteOn(n, o = {}) {
      const a = soundContext();
      if (!a || !Number.isInteger(n.hole) || n.hole < 1 || n.hole > 10 || (n.breath !== "blow" && n.breath !== "draw")) return;
      const r = rigFor(a);
      const at = Math.max(o.at ?? 0, a.ctx.currentTime);
      const key = `${n.hole}${n.breath}`;
      const prev = held.get(key);
      if (prev) { release(prev, at); held.delete(key); }
      for (const [k, v] of held) {
        if (held.size < MAX_VOICES) break;
        release(v, at);
        held.delete(k);
      }
      const vel = Math.min(1, Math.max(0, o.velocity ?? 0.85));
      const v = sound(a, r, n, at, vel, Math.max(0, o.slide ?? 0), Math.max(0, o.vibrato ?? 1));
      const first = v.srcs[0];
      if (first) first.onended = () => { live.delete(v); v.amp.disconnect(); };
      held.set(key, v);
      live.add(v);
    },
    noteOff(n, o = {}) {
      const key = `${n.hole}${n.breath}`;
      const v = held.get(key);
      if (!v) return;
      release(v, o.at ?? 0);
      held.delete(key);
    },
    allOff() {
      for (const v of live) release(v, 0);
      held.clear();
    },
  };
}

// ------------------------------------------------------------------------------------------------ the agent's player

interface Run { timer: ReturnType<typeof setInterval>; timeouts: Set<ReturnType<typeof setTimeout>> }

/** The agent at the fire: fits the song to the harp, plays it on `voice` ahead of the audio clock with a little swing,
 *  a slide up from a semitone below into notes longer than a beat, accented beats and breaths between repeated notes. */
export function createHarpPlayer(voice: HarpVoice): HarpPlayer {
  let run: Run | null = null;
  let skipped = 0;

  const halt = (): boolean => {
    if (!run) return false;
    clearInterval(run.timer);
    for (const t of run.timeouts) clearTimeout(t);
    run = null;
    return true;
  };

  return {
    play(song, o = {}) {
      if (halt()) voice.allOff();
      const fit = fitSong(song);
      const s = fit ? fit.song : song;
      const tempo = Number.isFinite(o.tempo) && (o.tempo ?? 0) > 0 ? Math.min(4, Math.max(0.25, o.tempo ?? 1)) : 1;
      const bpm = (Number.isFinite(s.bpm) && s.bpm > 0 ? s.bpm : 100) * tempo;
      const spb = 60 / bpm;
      const sched = scheduleOf(s, bpm, o.swing ?? AGENT_SWING);
      const notes = sched.map((e) => (e.midi > 0 ? noteFor(e.midi) : null));
      skipped = sched.filter((e, i) => e.midi > 0 && !notes[i]).length;
      const beatPos: number[] = [];
      let pos = 0;
      for (const st of s.steps) { beatPos.push(pos); pos += Number.isFinite(st.beats) && st.beats > 0 ? st.beats : 0; }

      const a = soundContext();
      const clock = (): number => (a ? a.ctx.currentTime : performance.now() / 1000);
      const t0 = clock() + LEAD_IN;
      const last = sched[sched.length - 1];
      const endAt = t0 + (last ? last.at + last.dur : 0) + RELEASE;
      const timeouts = new Set<ReturnType<typeof setTimeout>>();
      let next = 0;

      const step = (i: number): void => {
        const e = sched[i];
        if (!e) return;
        const n = notes[i] ?? null;
        const at = t0 + e.at;
        if (n) {
          const after = notes[i + 1];
          const same = !!after && after.hole === n.hole && after.breath === n.breath;
          const gap = same ? Math.min(0.06, e.dur * 0.2) : Math.min(0.025, e.dur * 0.08);
          const beats = e.dur / spb;
          const onBeat = Math.abs((beatPos[i] ?? 0) % 1) < 1e-6;
          voice.noteOn(n, { at, velocity: onBeat ? 0.88 : 0.76, slide: beats > 1.01 ? Math.min(0.12, spb * 0.25) : 0, vibrato: 1 });
          voice.noteOff(n, { at: at + Math.max(0.04, e.dur - gap) });
        }
        const onStep = o.onStep;
        if (onStep) {
          const id = setTimeout(() => { timeouts.delete(id); onStep(i, n, e.at); }, Math.max(0, (at - clock()) * 1000));
          timeouts.add(id);
        }
      };

      const pump = (): void => {
        const now = clock();
        while (next < sched.length) {
          const e = sched[next];
          if (!e || t0 + e.at >= now + LOOKAHEAD) break;
          step(next++);
        }
        if (next >= sched.length && now >= endAt && timeouts.size === 0) {
          halt();
          o.onEnd?.();
        }
      };

      run = { timer: setInterval(pump, TICK_MS), timeouts };
      pump();
    },
    stop() {
      if (halt()) voice.allOff();
    },
    playing: () => run !== null,
    skipped: () => skipped,
  };
}
