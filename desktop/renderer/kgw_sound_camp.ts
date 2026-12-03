// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sound_camp.ts - P-WORLDS.KG16 (ADR-0721): the camp's sounds, synthesized with WebAudio on the
// world's shared context and master gain (kgw_sound.ts soundContext, noise and glide; no audio files). The spit
// roast's sizzle is the one sound that loops: a bed of filtered noise whose level eases to what the roast asks for,
// with fat pops and crackles scheduled at random while it runs; stop() fades it and frees every node. The rest are
// one-shots: a bite, the bow's creak as it draws, the string's twang and the arrow's whoosh, the arrow landing (in
// an animal, the ground or a tree), a flare-up's whoosh, and a sparkle for a find (longer for a rarer one).

import type { KgwRarity } from "./kgw_parts.ts";
import { glide, noise, soundContext } from "./kgw_sound.ts";

type Audio = { ctx: AudioContext; out: GainNode };

/** The sizzle bed's level at full sizzle (the master gain is about 0.55). */
const BED = 0.16;
/** Seconds the bed takes to ease to a new level (time constant), and to fade out on stop. */
const EASE = 0.25;
const FADE = 0.2;

let bedBuf: AudioBuffer | null = null;

/** Two seconds of white noise, looped by the sizzle bed (one buffer per sample rate). */
function bedBuffer(a: Audio): AudioBuffer {
  if (!bedBuf || bedBuf.sampleRate !== a.ctx.sampleRate) {
    bedBuf = a.ctx.createBuffer(1, a.ctx.sampleRate * 2, a.ctx.sampleRate);
    const d = bedBuf.getChannelData(0);
    for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
  }
  return bedBuf;
}

/** The spit's sizzle: a looped noise bed through a band-pass (brighter as it gets hotter) with random pops while it
 *  runs. `set(level)` 0..1 eases the bed and the pops' rate; `stop()` fades out and frees the nodes. Null on a page
 *  with no AudioContext. */
export function startSizzle(): { set(level: number): void; stop(): void } | null {
  const a = soundContext();
  if (!a) return null;
  const src = a.ctx.createBufferSource();
  src.buffer = bedBuffer(a);
  src.loop = true;
  const band = a.ctx.createBiquadFilter();
  band.type = "bandpass";
  band.frequency.value = 3200;
  band.Q.value = 0.7;
  const high = a.ctx.createBiquadFilter();
  high.type = "highpass";
  high.frequency.value = 900;
  const g = a.ctx.createGain();
  g.gain.value = 0;
  src.connect(band).connect(high).connect(g).connect(a.out);
  src.start(a.ctx.currentTime, Math.random() * 1.5);

  let level = 0;
  let live = true;
  let timer = 0;

  /** One pop or crackle now, then the next after a wait that shortens as it sizzles harder. */
  const pop = (): void => {
    if (!live) return;
    if (level > 0.03 && a.ctx.state !== "closed") {
      const t = a.ctx.currentTime + 0.01;
      if (Math.random() < 0.7) {
        noise(a, t, 0.02 + Math.random() * 0.04, { type: "bandpass", f0: 1800 + Math.random() * 4200, q: 2.5, level: (0.05 + Math.random() * 0.12) * level, attack: 0.002 });
      } else {
        // a fat pop: a tiny pitched tick under a noise snap
        glide(a, t, "triangle", 900 + Math.random() * 700, 300, 0.04, 0.05 * level);
        noise(a, t, 0.05, { type: "highpass", f0: 2500, level: 0.14 * level, attack: 0.002 });
      }
    }
    const wait = 50 + Math.random() * (level > 0.03 ? 380 / (0.4 + level) : 400);
    timer = window.setTimeout(pop, wait);
  };
  timer = window.setTimeout(pop, 80);

  return {
    set(v: number) {
      if (!live) return;
      const k = Math.min(1, Math.max(0, Number.isFinite(v) ? v : 0));
      if (Math.abs(k - level) < 0.005) return;
      level = k;
      try {
        const t = a.ctx.currentTime;
        g.gain.setTargetAtTime(BED * k, t, EASE);
        band.frequency.setTargetAtTime(2400 + 2200 * k, t, EASE);
      } catch { /* the context closed with the world */ }
    },
    stop() {
      if (!live) return;
      live = false;
      window.clearTimeout(timer);
      const free = (): void => {
        src.disconnect();
        band.disconnect();
        high.disconnect();
        g.disconnect();
      };
      try {
        const t = a.ctx.currentTime;
        g.gain.cancelScheduledValues(t);
        g.gain.setValueAtTime(g.gain.value, t);
        g.gain.linearRampToValueAtTime(0, t + FADE);
        src.onended = free;
        src.stop(t + FADE + 0.02);
      } catch {
        free();
      }
    },
  };
}

/** A bite: a crisp crunch of skin and a softer second chew. */
export function playBite(): void {
  const a = soundContext();
  if (!a) return;
  const t = a.ctx.currentTime;
  noise(a, t, 0.11, { type: "bandpass", f0: 2600, f1: 900, q: 1.2, level: 0.28, attack: 0.004 });
  noise(a, t + 0.06, 0.09, { type: "lowpass", f0: 1400, f1: 500, level: 0.16, attack: 0.004 });
  noise(a, t + 0.2, 0.08, { type: "lowpass", f0: 900, f1: 400, level: 0.08 });
}

/** The bow drawing: a wooden creak and the string stretching, higher and louder as `level` (0..1) grows. */
export function playBowDraw(level: number): void {
  const a = soundContext();
  if (!a) return;
  const k = Math.min(1, Math.max(0, Number.isFinite(level) ? level : 0));
  const t = a.ctx.currentTime;
  glide(a, t, "sawtooth", 70 + 50 * k, 85 + 70 * k, 0.22, 0.025 + 0.03 * k);
  noise(a, t, 0.2, { type: "bandpass", f0: 700 + 600 * k, f1: 900 + 900 * k, q: 9, level: 0.04 + 0.06 * k, attack: 0.05 });
}

/** The arrow loosed: the string's twang and the arrow's whoosh. */
export function playBowRelease(): void {
  const a = soundContext();
  if (!a) return;
  const t = a.ctx.currentTime;
  glide(a, t, "triangle", 240, 130, 0.28, 0.2);
  glide(a, t, "sine", 120, 90, 0.18, 0.12);
  noise(a, t + 0.01, 0.32, { type: "bandpass", f0: 1600, f1: 420, q: 1.6, level: 0.16, attack: 0.02 });
}

/** The arrow landing: a soft thump in an animal, a dull thud in the ground, a woody thunk and a quiver in a tree. */
export function playArrowHit(kind: "animal" | "ground" | "tree"): void {
  const a = soundContext();
  if (!a) return;
  const t = a.ctx.currentTime;
  if (kind === "animal") {
    noise(a, t, 0.16, { type: "lowpass", f0: 520, f1: 160, level: 0.32, attack: 0.003 });
    glide(a, t, "sine", 130, 62, 0.14, 0.22);
  } else if (kind === "ground") {
    noise(a, t, 0.12, { type: "lowpass", f0: 1100, f1: 240, level: 0.26, attack: 0.003 });
    noise(a, t + 0.02, 0.18, { type: "bandpass", f0: 2600, q: 1.5, level: 0.05 });
  } else {
    glide(a, t, "triangle", 330, 190, 0.12, 0.26);
    noise(a, t, 0.06, { type: "bandpass", f0: 1500, q: 4, level: 0.22, attack: 0.002 });
    glide(a, t + 0.03, "sine", 185, 172, 0.42, 0.06);
  }
}

/** A flare-up: fat catching on the coals, a rising whoosh over a low rumble. */
export function playFlare(): void {
  const a = soundContext();
  if (!a) return;
  const t = a.ctx.currentTime;
  noise(a, t, 0.7, { type: "lowpass", f0: 280, f1: 2600, q: 0.9, level: 0.32, attack: 0.16 });
  glide(a, t, "sine", 72, 48, 0.6, 0.14);
  for (let i = 0; i < 4; i++) noise(a, t + 0.1 + i * 0.09 + Math.random() * 0.05, 0.03, { type: "bandpass", f0: 3000 + Math.random() * 2500, q: 3, level: 0.08 });
}

/** The notes of a find's sparkle (a major pentatonic run); a rarer find plays more of them. */
const FIND_NOTES: readonly number[] = [783.99, 880, 1046.5, 1174.66, 1318.51, 1567.98];
const FIND_COUNT: Readonly<Record<KgwRarity, number>> = { common: 2, uncommon: 3, rare: 4, legendary: 6 };

/** A find inside the meal: a glassy sparkle, two notes for a common find up to a six-note run for a legendary one. */
export function playFind(rarity: KgwRarity): void {
  const a = soundContext();
  if (!a) return;
  const t = a.ctx.currentTime;
  const n = FIND_COUNT[rarity];
  for (let i = 0; i < n; i++) {
    const f = FIND_NOTES[i] ?? 1567.98;
    glide(a, t + i * 0.085, "sine", f, f * 1.003, 0.9, 0.11);
    glide(a, t + i * 0.085, "sine", f * 2.01, f * 2.0, 0.4, 0.03);
  }
  if (rarity === "legendary") noise(a, t + n * 0.085, 0.8, { type: "highpass", f0: 5000, level: 0.05, attack: 0.2 });
}

/** P-WORLDS.KG18 (ADR-0733): the roast left on the spit calls (soft, never startling): "perfect" a warm rising two-note
 *  chime, "burning" two low pips over a short hiss of fat. */
export function playRoastCue(kind: "perfect" | "burning"): void {
  const a = soundContext();
  if (!a) return;
  const t = a.ctx.currentTime;
  if (kind === "perfect") {
    glide(a, t, "sine", 659.25, 661, 0.55, 0.07);
    glide(a, t + 0.16, "sine", 987.77, 990, 0.8, 0.07);
    glide(a, t + 0.16, "triangle", 1975.5, 1975.5, 0.35, 0.015);
    return;
  }
  glide(a, t, "triangle", 330, 300, 0.16, 0.08);
  glide(a, t + 0.22, "triangle", 330, 290, 0.2, 0.08);
  noise(a, t, 0.5, { type: "bandpass", f0: 3500, q: 0.8, level: 0.035, attack: 0.05 });
}
