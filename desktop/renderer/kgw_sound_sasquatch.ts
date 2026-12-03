// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sound_sasquatch.ts - P-WORLDS.KG19 (ADR-0734): the Sasquatch's sounds, synthesized with WebAudio
// on the world's shared context and master gain (kgw_sound.ts soundContext, noise and glide; no audio files), so the
// world's own level applies to them. Each sound out in the woods goes through its own short-lived bus: a gain for its
// distance and a stereo pan for its side (`at`: the owner's { gain, pan } from the listener), freed when it ends.
//
// The run is a draft horse's: a deep foot thump on every step (a sub drop under a dull ground hit and a crunch), and
// big chest huffs, now and then a snort, the nostrils fluttering (a train of short noise bursts, about 30 a second).
// At the house: a deep boom on the wall, the timbers' low knock and everything inside rattling. A warning far off: a
// rising whoop with its echo, then two knocks of wood on wood. Caught at the bow: an arrow's crack; a growl and a roar.
// At the fire, as a friend: a happy rumble, and a hum along with the harmonica an octave or two down.

import { glide, noise, soundContext } from "./kgw_sound.ts";

type Audio = { ctx: AudioContext; out: GainNode };
/** Where a sound comes from, as the listener hears it: its level 0..1 and its pan -1 (left) .. 1 (right). */
export interface SqHeard { gain: number; pan: number }

const NEAR: SqHeard = { gain: 1, pan: 0 };

/** One sound's bus (its distance and side) into the world's master gain, disconnected after `life` seconds; null when
 *  there is no audio or it would be inaudible. */
function bus(at: SqHeard, life: number): Audio | null {
  const a = soundContext();
  if (!a || !(at.gain > 0.01)) return null;
  const g = a.ctx.createGain();
  g.gain.value = Math.min(1.5, at.gain);
  const p = a.ctx.createStereoPanner();
  p.pan.value = Math.max(-1, Math.min(1, Number.isFinite(at.pan) ? at.pan : 0));
  g.connect(p).connect(a.out);
  window.setTimeout(() => { g.disconnect(); p.disconnect(); }, (life + 0.4) * 1000);
  return { ctx: a.ctx, out: g };
}

/** A heavy foot coming down: a sub thump, a dull hit in the ground, the crunch of litter. `power` 0..1. */
export function playSqStep(at: SqHeard, power: number): void {
  const a = bus(at, 0.5);
  if (!a) return;
  const t = a.ctx.currentTime + 0.005, k = Math.max(0.2, Math.min(1, power));
  glide(a, t, "sine", 92, 36, 0.24, 0.55 * k);
  noise(a, t, 0.16, { type: "lowpass", f0: 420, f1: 110, level: 0.32 * k, attack: 0.004 });
  noise(a, t + 0.01, 0.07, { type: "bandpass", f0: 1900, q: 1.1, level: 0.06 * k, attack: 0.003 });
}

/** A big chest huff at a run (a draft horse's breath); with `snort`, the nostrils flutter after it. */
export function playSqHuff(at: SqHeard, power: number, snort: boolean): void {
  const a = bus(at, snort ? 1.1 : 0.5);
  if (!a) return;
  const t = a.ctx.currentTime + 0.01, k = Math.max(0.2, Math.min(1, power));
  noise(a, t, 0.34, { type: "bandpass", f0: 560, f1: 250, q: 1.3, level: 0.24 * k, attack: 0.035 });
  glide(a, t, "sawtooth", 74, 52, 0.3, 0.035 * k);
  if (!snort) return;
  // the flutter: short bursts about 31 a second, falling away, then the last of the air
  for (let i = 0; i < 12; i++) noise(a, t + 0.3 + i * 0.032, 0.026, { type: "bandpass", f0: 980, f1: 720, q: 2.2, level: 0.14 * k * (1 - i / 14), attack: 0.003 });
  noise(a, t + 0.7, 0.3, { type: "highpass", f0: 1400, level: 0.05 * k, attack: 0.02 });
}

/** A fist on the house: a deep boom, the timbers' knock and the rattle of things inside. Heard from inside. */
export function playSqThud(power: number): void {
  const a = bus(NEAR, 1.2);
  if (!a) return;
  const t = a.ctx.currentTime + 0.005, k = Math.max(0.4, Math.min(1, power));
  glide(a, t, "sine", 64, 27, 0.95, 0.6 * k);
  glide(a, t, "triangle", 120, 58, 0.26, 0.2 * k);
  noise(a, t, 0.55, { type: "lowpass", f0: 320, f1: 70, level: 0.4 * k, attack: 0.004 });
  for (let i = 0; i < 9; i++) {
    const at = t + 0.05 + Math.random() * 0.4;
    noise(a, at, 0.03, { type: "bandpass", f0: 2400 + Math.random() * 2800, q: 6, level: (0.04 + Math.random() * 0.05) * k, attack: 0.002 });
  }
  glide(a, t + 0.08, "sine", 2380, 2350, 0.12, 0.018 * k);
}

/** A warning far off: a whoop rising and falling with its echo off the hills, then two knocks of wood on wood. */
export function playSqWhoop(at: SqHeard): void {
  const a = bus(at, 2.6);
  if (!a) return;
  const t = a.ctx.currentTime + 0.01;
  for (const [dt, lv] of [[0, 0.14], [0.42, 0.045]] as const) {
    glide(a, t + dt, "sine", 330, 570, 0.5, lv);
    glide(a, t + dt + 0.48, "sine", 570, 410, 0.65, lv * 0.9);
    noise(a, t + dt, 1.0, { type: "bandpass", f0: 480, q: 3, level: lv * 0.25, attack: 0.1 });
  }
  for (const dt of [1.55, 1.85]) {
    glide(a, t + dt, "triangle", 170, 120, 0.08, 0.16);
    noise(a, t + dt, 0.05, { type: "bandpass", f0: 900, q: 4, level: 0.12, attack: 0.002 });
  }
}

/** It caught the arrow: the shaft cracking in its hands. */
export function playSqSnap(at: SqHeard): void {
  const a = bus(at, 0.4);
  if (!a) return;
  const t = a.ctx.currentTime + 0.01;
  noise(a, t, 0.045, { type: "highpass", f0: 2800, level: 0.34, attack: 0.002 });
  glide(a, t, "triangle", 900, 260, 0.06, 0.1);
  noise(a, t + 0.05, 0.03, { type: "bandpass", f0: 1600, q: 3, level: 0.12, attack: 0.002 });
}

/** A growl that swells into a roar. */
export function playSqRoar(at: SqHeard): void {
  const a = bus(at, 1.3);
  if (!a) return;
  const t = a.ctx.currentTime + 0.02;
  glide(a, t, "sawtooth", 118, 72, 1.0, 0.13);
  glide(a, t, "square", 61, 48, 0.9, 0.05);
  noise(a, t, 1.0, { type: "bandpass", f0: 420, f1: 300, q: 0.8, level: 0.22, attack: 0.12 });
}

/** Cupping lake water: a little splash and a slurp. */
export function playSqSip(at: SqHeard): void {
  const a = bus(at, 0.5);
  if (!a) return;
  const t = a.ctx.currentTime + 0.01;
  noise(a, t, 0.18, { type: "bandpass", f0: 1500, f1: 600, q: 1.4, level: 0.08, attack: 0.01 });
  glide(a, t + 0.2, "sine", 520, 300, 0.12, 0.03);
}

/** Its happy rumble at the fire: a low warm "hm-hm". */
export function playSqRumble(at: SqHeard): void {
  const a = bus(at, 1.2);
  if (!a) return;
  const t = a.ctx.currentTime + 0.01;
  glide(a, t, "sine", 96, 112, 0.45, 0.16);
  glide(a, t + 0.5, "sine", 104, 92, 0.55, 0.14);
  noise(a, t, 0.9, { type: "lowpass", f0: 260, level: 0.05, attack: 0.05 });
}

/** Humming along with the harmonica: the note two octaves down, soft. */
export function playSqHum(at: SqHeard, freq: number): void {
  const a = bus(at, 0.7);
  if (!a || !(freq > 0)) return;
  const t = a.ctx.currentTime + 0.01, f = freq / 4;
  glide(a, t, "sine", f, f, 0.5, 0.09);
  glide(a, t, "triangle", f / 2, f / 2, 0.5, 0.035);
}
