// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sound.ts - P-WORLDS.KG3 (ADR-0709): the Knowledge World's sound effects, synthesized with
// WebAudio (no audio files ship with the app). One shared AudioContext, created on the first sound (after a user
// gesture, so autoplay rules allow it) and closed with the world. Every effect is a few oscillators and a noise burst
// through short envelopes; nothing loops, so a sound cannot outlive its few seconds. P-WORLDS.KG7 (ADR-0713) adds
// fishing's sounds: the cast, plops, reel clicks, splashes, the line snapping and the predators. P-WORLDS.KG11
// (ADR-0716) adds the brass: the forged item's trumpet fanfare and the tier-up sting.

let ctx: AudioContext | null = null;
let master: GainNode | null = null;

function audio(): { ctx: AudioContext; out: GainNode } | null {
  if (typeof AudioContext === "undefined") return null;
  if (!ctx || ctx.state === "closed") {
    try { ctx = new AudioContext(); } catch { return null; }
    master = ctx.createGain();
    master.gain.value = 0.55;
    master.connect(ctx.destination);
  }
  if (ctx.state === "suspended") void ctx.resume().catch(() => {});
  return master ? { ctx, out: master } : null;
}

/** P-WORLDS.KG12 (ADR-0717): the shared context and master gain, for voices that live outside this file (the
 *  harmonica); null on a page with no AudioContext. */
export function soundContext(): { ctx: AudioContext; out: GainNode } | null {
  return audio();
}

/** A struck partial: a sine at `freq` that rises in a few ms and rings down over `decay` seconds. */
function partial(a: { ctx: AudioContext; out: GainNode }, at: number, freq: number, level: number, decay: number): void {
  const o = a.ctx.createOscillator();
  const g = a.ctx.createGain();
  o.type = "sine";
  o.frequency.setValueAtTime(freq, at);
  g.gain.setValueAtTime(0, at);
  g.gain.linearRampToValueAtTime(level, at + 0.006);
  g.gain.exponentialRampToValueAtTime(0.0001, at + decay);
  o.connect(g).connect(a.out);
  o.start(at);
  o.stop(at + decay + 0.05);
}

/** A brass hand bell: inharmonic partials (the classic bell ratios), a bright strike, two rings like a shaken bell. */
export function playBell(): void {
  const a = audio();
  if (!a) return;
  const base = 880;
  const ratios: readonly [number, number, number][] = [[0.5, 0.18, 2.6], [1, 0.32, 2.2], [1.183, 0.14, 1.6], [1.506, 0.12, 1.3], [2, 0.1, 1.0], [2.74, 0.06, 0.6], [3.76, 0.04, 0.4]];
  for (const strike of [0, 0.34]) {
    const t = a.ctx.currentTime + strike;
    const gain = strike ? 0.6 : 1;
    for (const [r, lvl, dec] of ratios) partial(a, t, base * r, lvl * gain, dec);
  }
}

/** P-WORLDS.KG4 (ADR-0710): the reward fanfare, a rising sparkle of glassy notes (a major arpeggio and its octave). */
export function playChime(): void {
  const a = audio();
  if (!a) return;
  const notes = [523.25, 659.25, 783.99, 1046.5, 1318.5];
  notes.forEach((f, i) => {
    const t = a.ctx.currentTime + i * 0.09;
    partial(a, t, f, 0.16, 1.4);
    partial(a, t, f * 2.01, 0.05, 0.6);
  });
}

// ------------------------------------------------------------------------------------------------ P-WORLDS.KG7: fishing

let noiseBuf: AudioBuffer | null = null;

/** A filtered white-noise burst: the filter sweeps f0 to f1, the level rises in `attack` and falls away by `dur`. */
export function noise(a: { ctx: AudioContext; out: GainNode }, at: number, dur: number, o: { type: BiquadFilterType; f0: number; f1?: number; q?: number; level: number; attack?: number }): void {
  if (!noiseBuf || noiseBuf.sampleRate !== a.ctx.sampleRate) {
    noiseBuf = a.ctx.createBuffer(1, a.ctx.sampleRate, a.ctx.sampleRate);
    const d = noiseBuf.getChannelData(0);
    for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
  }
  const src = a.ctx.createBufferSource();
  src.buffer = noiseBuf;
  src.loop = true; // started at a random offset; stop() below bounds it
  const f = a.ctx.createBiquadFilter();
  f.type = o.type;
  f.Q.value = o.q ?? 0.8;
  f.frequency.setValueAtTime(o.f0, at);
  if (o.f1 !== undefined) f.frequency.exponentialRampToValueAtTime(o.f1, at + dur);
  const g = a.ctx.createGain();
  const atk = o.attack ?? 0.008;
  g.gain.setValueAtTime(0, at);
  g.gain.linearRampToValueAtTime(o.level, at + atk);
  g.gain.exponentialRampToValueAtTime(0.0001, at + dur);
  src.connect(f).connect(g).connect(a.out);
  src.start(at, Math.random() * 0.5);
  src.stop(at + dur + 0.05);
}

/** A pitched tone that glides from f0 to f1 over `dur` (a plop's drop, a chirp, a snap's twang). */
export function glide(a: { ctx: AudioContext; out: GainNode }, at: number, type: OscillatorType, f0: number, f1: number, dur: number, level: number): void {
  const o = a.ctx.createOscillator();
  const g = a.ctx.createGain();
  o.type = type;
  o.frequency.setValueAtTime(f0, at);
  o.frequency.exponentialRampToValueAtTime(f1, at + dur);
  g.gain.setValueAtTime(0, at);
  g.gain.linearRampToValueAtTime(level, at + 0.005);
  g.gain.exponentialRampToValueAtTime(0.0001, at + dur);
  o.connect(g).connect(a.out);
  o.start(at);
  o.stop(at + dur + 0.05);
}

/** The cast: a rod swishing through the air and the reel's spool zinging out. */
export function playCast(): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  noise(a, t, 0.32, { type: "bandpass", f0: 500, f1: 2600, q: 1.4, level: 0.35, attack: 0.12 });
  for (let i = 0; i < 9; i++) noise(a, t + 0.12 + i * 0.045 * (1 + i * 0.12), 0.03, { type: "bandpass", f0: 4200 - i * 180, q: 6, level: 0.07 });
}

/** A water plop (the bobber landing, a nibble's dip, the bite's tug); `size` 0.3 tiny .. 1.5 big. */
export function playPlop(size = 1): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  const s = Math.max(0.2, Math.min(2, size));
  glide(a, t, "sine", 1100 / Math.sqrt(s), 240 / Math.sqrt(s), 0.09 + 0.05 * s, 0.22 * Math.min(1, s));
  noise(a, t, 0.08 + 0.08 * s, { type: "lowpass", f0: 1800, f1: 400, level: 0.12 * s });
}

/** One click of the reel's pawl; a tight line clicks higher. */
export function playReel(tension = 0.5): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  const k = Math.max(0, Math.min(1.2, tension));
  noise(a, t, 0.025, { type: "bandpass", f0: 2600 + 1600 * k, q: 8, level: 0.16 });
  partial(a, t, 1300 + 700 * k, 0.03, 0.03);
}

/** A splash: a wash of noise and a few droplets; `size` 0.5 a flick .. 2 a big fish thrashing. */
export function playSplash(size = 1): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  const s = Math.max(0.3, Math.min(2.5, size));
  noise(a, t, 0.35 + 0.3 * s, { type: "lowpass", f0: 3200, f1: 500, level: 0.25 * Math.min(1.4, s), attack: 0.01 });
  noise(a, t + 0.02, 0.2 + 0.1 * s, { type: "highpass", f0: 2500, level: 0.08 * s });
  const drops = 3 + Math.round(3 * s);
  for (let i = 0; i < drops; i++) {
    const at = t + 0.08 + Math.random() * (0.35 + 0.2 * s);
    glide(a, at, "sine", 1400 + Math.random() * 1400, 500 + Math.random() * 300, 0.06, 0.05);
  }
}

/** The line snapping: a sharp crack and a twang falling away. */
export function playSnap(): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  noise(a, t, 0.05, { type: "highpass", f0: 3000, level: 0.4, attack: 0.002 });
  glide(a, t, "triangle", 1900, 300, 0.4, 0.14);
  glide(a, t, "sine", 950, 160, 0.5, 0.08);
}

/** A predator: "warn" as it comes (the alligator's hissing growl, the otter's chirps, the shark's two low notes);
 *  "strike" as it takes the fish (a growl or a crash with a splash). */
export function playPredator(kind: "alligator" | "otter" | "shark", phase: "warn" | "strike"): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  if (kind === "otter") {
    const n = phase === "warn" ? 3 : 5;
    for (let i = 0; i < n; i++) glide(a, t + i * 0.13, "sine", 1700 + 200 * i, 2700 + 150 * i, 0.09, 0.08);
    if (phase === "strike") playSplash(1.2);
    return;
  }
  if (kind === "shark") {
    if (phase === "warn") {
      // two low notes, again, a little faster
      for (const [dt, f] of [[0, 82.4], [0.42, 87.3], [1.1, 82.4], [1.4, 87.3]] as const) {
        const o = a.ctx.createOscillator();
        const g = a.ctx.createGain();
        const lp = a.ctx.createBiquadFilter();
        o.type = "sawtooth";
        o.frequency.setValueAtTime(f, t + dt);
        lp.type = "lowpass";
        lp.frequency.value = 420;
        g.gain.setValueAtTime(0, t + dt);
        g.gain.linearRampToValueAtTime(0.22, t + dt + 0.03);
        g.gain.exponentialRampToValueAtTime(0.0001, t + dt + 0.34);
        o.connect(lp).connect(g).connect(a.out);
        o.start(t + dt);
        o.stop(t + dt + 0.4);
      }
      return;
    }
    noise(a, t, 0.9, { type: "lowpass", f0: 900, f1: 120, level: 0.35, attack: 0.02 });
    playSplash(2);
    return;
  }
  // the alligator: a low rumbling growl (a sawtooth shaken by a fast tremolo) under a hiss
  const dur = phase === "warn" ? 1.3 : 0.8;
  const o = a.ctx.createOscillator();
  const lfo = a.ctx.createOscillator();
  const lfoGain = a.ctx.createGain();
  const trem = a.ctx.createGain();
  const lp = a.ctx.createBiquadFilter();
  const g = a.ctx.createGain();
  o.type = "sawtooth";
  o.frequency.setValueAtTime(phase === "warn" ? 62 : 75, t);
  o.frequency.linearRampToValueAtTime(phase === "warn" ? 52 : 58, t + dur);
  lfo.frequency.value = 17;
  lfoGain.gain.value = 0.4;
  trem.gain.value = 0.6;
  lp.type = "lowpass";
  lp.frequency.value = 380;
  g.gain.setValueAtTime(0, t);
  g.gain.linearRampToValueAtTime(0.3, t + 0.12);
  g.gain.setValueAtTime(0.3, t + dur * 0.6);
  g.gain.exponentialRampToValueAtTime(0.0001, t + dur);
  lfo.connect(lfoGain);
  lfoGain.connect(trem.gain);
  o.connect(lp).connect(trem).connect(g).connect(a.out);
  o.start(t);
  lfo.start(t);
  o.stop(t + dur + 0.05);
  lfo.stop(t + dur + 0.05);
  if (phase === "warn") noise(a, t + 0.05, 1.0, { type: "highpass", f0: 3500, level: 0.07, attack: 0.25 });
  else { noise(a, t, 0.18, { type: "bandpass", f0: 900, q: 2, level: 0.3, attack: 0.002 }); playSplash(1.8); }
}

/** P-WORLDS.KG8 (ADR-0714): the forge: two hammer strikes on the anvil (a bright metal clang of inharmonic partials over
 *  a short noise hit), the second softer, then a shimmer as the new find cools. */
export function playForge(): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime;
  for (const [at, lv] of [[0, 1], [0.32, 0.6]] as const) {
    noise(a, t + at, 0.06, { type: "bandpass", f0: 2600, q: 1.2, level: 0.32 * lv, attack: 0.001 });
    for (const [f, l, d] of [[523, 0.11, 1.1], [1397, 0.07, 0.8], [2213, 0.05, 0.6], [3089, 0.03, 0.4]] as const) partial(a, t + at, f, l * lv, d);
  }
  for (let i = 0; i < 4; i++) partial(a, t + 0.75 + i * 0.07, 1568 * (1 + i * 0.25), 0.03, 0.9);
}

// ------------------------------------------------------------------------------------------------ P-WORLDS.KG11: brass

/** One brass voice: two slightly detuned sawtooths through a low-pass that opens with the attack (the brassy "blat")
 *  and settles, a swell then a sustain, and a vibrato that fades in after the attack. `bright` scales the filter. */
function brass(a: { ctx: AudioContext; out: GainNode }, at: number, freq: number, dur: number, level: number, bright = 1): void {
  const len = Math.max(0.2, dur);
  const lp = a.ctx.createBiquadFilter();
  lp.type = "lowpass";
  lp.Q.value = 1.4;
  lp.frequency.setValueAtTime(freq * 1.4, at);
  lp.frequency.linearRampToValueAtTime(Math.min(freq * 6 * bright, 7000), at + 0.06);
  lp.frequency.exponentialRampToValueAtTime(Math.min(freq * 3.4 * bright, 4800), at + 0.26);
  const g = a.ctx.createGain();
  g.gain.setValueAtTime(0, at);
  g.gain.linearRampToValueAtTime(level, at + 0.045);
  g.gain.linearRampToValueAtTime(level * 0.72, at + 0.14);
  g.gain.setValueAtTime(level * 0.72, at + Math.max(0.15, len - 0.14));
  g.gain.exponentialRampToValueAtTime(0.0001, at + len);
  const vib = a.ctx.createOscillator();
  const vibDepth = a.ctx.createGain();
  vib.frequency.value = 5.4;
  vibDepth.gain.setValueAtTime(0, at);
  vibDepth.gain.linearRampToValueAtTime(freq * 0.007, at + Math.min(0.4, len));
  vib.connect(vibDepth);
  for (const detune of [-5, 6]) {
    const o = a.ctx.createOscillator();
    o.type = "sawtooth";
    o.frequency.setValueAtTime(freq, at);
    o.detune.value = detune;
    vibDepth.connect(o.frequency);
    o.connect(lp);
    o.start(at);
    o.stop(at + len + 0.05);
  }
  lp.connect(g).connect(a.out);
  vib.start(at);
  vib.stop(at + len + 0.05);
}

/** P-WORLDS.KG14 (ADR-0719): an agent asks for approval: a soft two-note ping (E5 then A5, glassy and short), clear
 *  over the fire's crackle and the harmonica but never startling. */
export function playAsk(): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime + 0.01;
  partial(a, t, 659.25, 0.09, 0.5);
  partial(a, t, 659.25 * 2.01, 0.02, 0.25);
  partial(a, t + 0.14, 880, 0.1, 0.7);
  partial(a, t + 0.14, 880 * 2.01, 0.025, 0.3);
}

/** P-WORLDS.KG11 (ADR-0716): the forged item's reveal, a trumpet fanfare of about 2.5 s: a rising call of three notes
 *  (G4, C5, E5) and a held C major chord (C5, E5, G5 over a soft C4), the chord swelling under a short noise shimmer. */
export function playFanfare(): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime + 0.02;
  for (const [at, f] of [[0, 392], [0.2, 523.25], [0.4, 659.25]] as const) brass(a, t + at, f, 0.24, 0.12);
  const chord = t + 0.64;
  for (const [f, lv] of [[523.25, 0.085], [659.25, 0.075], [783.99, 0.07], [261.63, 0.05]] as const) brass(a, chord, f, 1.85, lv);
  noise(a, chord, 1.2, { type: "highpass", f0: 6000, level: 0.025, attack: 0.3 });
}

/** P-WORLDS.KG11 (ADR-0716): a new player tier, a bright two-chord brass sting (F major, then a higher C major that
 *  rings) with a glint of glassy partials on top. */
export function playTierUp(): void {
  const a = audio();
  if (!a) return;
  const t = a.ctx.currentTime + 0.02;
  for (const f of [349.23, 440, 523.25]) brass(a, t, f, 0.22, 0.075, 1.4);
  for (const f of [523.25, 659.25, 783.99, 1046.5]) brass(a, t + 0.24, f, 0.95, 0.065, 1.4);
  for (let i = 0; i < 3; i++) partial(a, t + 0.26 + i * 0.06, 2093 * (1 + i * 0.25), 0.035, 0.8);
}

/** Close the shared context (the world closed). */
export function closeSound(): void {
  const c = ctx;
  ctx = null;
  master = null;
  noiseBuf = null;
  if (c && c.state !== "closed") void c.close().catch(() => {});
}
