// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_sound.ts - P-WORLDS.KG3 (ADR-0709): the Knowledge World's sound effects, synthesized with
// WebAudio (no audio files ship with the app). One shared AudioContext, created on the first sound (after a user
// gesture, so autoplay rules allow it) and closed with the world. Every effect is a few oscillators and a noise burst
// through short envelopes; nothing loops, so a sound cannot outlive its few seconds.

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

/** Close the shared context (the world closed). */
export function closeSound(): void {
  const c = ctx;
  ctx = null;
  master = null;
  if (c && c.state !== "closed") void c.close().catch(() => {});
}
