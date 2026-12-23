// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for mix (see tests/differential.rs).
import {
  envelopeGainAt, mixSourceIds, mixTrack, normalizeEnvelope, renderMix, validateMix, type MixGraph,
} from "../../../../../harness/creator/mix.ts";

export default function cases(): Record<string, unknown[]> {
  let seed = 11;
  const rand = (n: number) => { seed = (seed * 1103515245 + 12345) % 2147483648; return Math.floor((seed / 2147483648) * n); };
  const pick = <T>(xs: readonly T[]): T => xs[rand(xs.length)]!;
  const hex = (b: Uint8Array) => Buffer.from(b).toString("hex");

  const sources = ([["a", 1, 40], ["b", 2, 25], ["c", 1, 3], ["d", 2, 0]] as const).map(([id, channels, frames]) => {
    const data = new Uint8Array(frames * channels * 2);
    const view = new DataView(data.buffer);
    for (let i = 0; i < frames * channels; i++) view.setInt16(i * 2, rand(65536) - 32768, true);
    return { id, channels, data };
  });
  const supplied = new Map(sources.map((s) => [s.id as string, { fmt: { channels: s.channels, sampleRate: 1000, bitsPerSample: 16 }, data: s.data }]));

  const renders: unknown[] = [];
  for (let n = 0; n < 50; n++) {
    const channels = pick([1, 2]);
    const tracks = Array.from({ length: 1 + rand(3) }, (_, t) => mixTrack({
      id: "t" + t,
      label: "L" + t,
      gain: pick([0, 0.5, 1, 1, 1.7]),
      pan: pick([0, -1, 1, 0.3, -0.65]),
      muted: rand(8) === 0,
      solo: rand(8) === 0,
      busId: pick([undefined, undefined, "bus"]),
      envelope: Array.from({ length: rand(3) }, () => ({ atMs: rand(50) + pick([0, 0.4, 0.5]), gain: pick([0, 0.25, 1, 2]) })),
      clips: Array.from({ length: rand(3) }, (_, c) => {
        const durationMs = 1 + rand(40) + pick([0, 0.5]);
        return { id: "c" + t + c, sourceId: pick(["a", "b", "c", "d", "silence"]), startMs: rand(20) + pick([0, 0.5]), durationMs, srcStartMs: pick([0, 0, 2, 50]), gain: pick([0, 0.5, 1, 1, 3]), fadeInMs: pick([0, durationMs / 4]), fadeOutMs: pick([0, durationMs / 2]) };
      }),
    }));
    const graph: MixGraph = { sampleRate: 1000, channels, bitsPerSample: 16, tracks, buses: [{ id: "bus", label: "B", gain: pick([0, 0.5, 1]), muted: rand(6) === 0 }], masterGain: pick([0.5, 1, 1.25]) };
    const r = renderMix(graph, supplied);
    renders.push({ in: graph, out: r.ok ? { ...r, wav: hex(r.wav) } : r, ids: mixSourceIds(graph), problems: validateMix(graph) });
  }

  const broken = [
    { sampleRate: 0, channels: 3, bitsPerSample: 8, masterGain: -1, buses: [], tracks: [] },
    { sampleRate: 1000, channels: 1, bitsPerSample: 16, masterGain: 1, buses: [], tracks: [
      { id: "t", label: "T", gain: -1, pan: -2, muted: false, solo: false, busId: "no", envelope: [{ atMs: 5, gain: 1 }, { atMs: 1, gain: -1 }], clips: [{ id: "c", sourceId: "a", startMs: -1, durationMs: 0, srcStartMs: -2, gain: -0.5, fadeInMs: -1, fadeOutMs: 2.5 }] },
      { id: "t", label: "T", gain: 1, pan: 0, muted: false, solo: false, busId: "", envelope: [], clips: [] },
    ] },
  ] as MixGraph[];

  const envelopes = Array.from({ length: 15 }, () => Array.from({ length: rand(6) }, () => ({ atMs: rand(30) - 3 + pick([0, 0.4, 0.5]), gain: rand(5) - 1 })));

  return {
    sources: sources.map((s) => ({ id: s.id, channels: s.channels, data: hex(s.data) })),
    renderMix: renders,
    validateMix: broken.map((g) => ({ in: g, out: validateMix(g) })),
    envelope: envelopes.map((points) => {
      const norm = normalizeEnvelope(points);
      return { in: points, out: { norm, at: [-5, 0, 3.5, 11, 40].map((ms) => envelopeGainAt(norm, ms)) } };
    }),
  };
}
