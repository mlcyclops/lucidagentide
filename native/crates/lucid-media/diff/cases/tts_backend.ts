// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the WAV helpers of tts_backend (see tests/differential.rs).
import { buildWav, concatWav, parseWav, type WavFormat } from "../../../../../harness/brief/tts_backend.ts";

const outcome = (f: () => unknown): unknown => {
  try { return f(); }
  catch (e) { return { error: (e as Error).message }; }
};
const parsed = (b: Uint8Array) => { const p = parseWav(b); return { fmt: p.fmt, data: [...p.data] }; };

export default function cases(): Record<string, unknown[]> {
  const fmts: WavFormat[] = [
    { channels: 1, sampleRate: 24000, bitsPerSample: 16 },
    { channels: 2, sampleRate: 48000, bitsPerSample: 16 },
    { channels: 1, sampleRate: 8000, bitsPerSample: 24 },
    { channels: 3, sampleRate: 44100, bitsPerSample: 8 },
  ];
  const datas = [[], [1], [1, 2, 3, 4, 5, 6, 7, 8]];
  const build: unknown[] = [];
  for (const fmt of fmts) for (const data of datas) build.push({ in: { fmt, data }, out: [...buildWav(fmt, new Uint8Array(data))] });

  const base = buildWav(fmts[0]!, new Uint8Array([5, 6, 7, 8]));
  const splice = (extra: number[]) => new Uint8Array([...base.subarray(0, 36), ...extra, ...base.subarray(36)]);
  const patch = (at: number, bytes: number[]) => { const b = base.slice(); b.set(bytes, at); return b; };
  const buffers: Uint8Array[] = [
    base,
    new Uint8Array(0),
    base.subarray(0, 11),
    base.subarray(0, 12),
    base.subarray(0, 36),
    base.subarray(0, 46),
    patch(0, [0x52, 0x49, 0x46, 0x58]),
    patch(8, [0x41, 0x56, 0x49, 0x20]),
    patch(40, [100, 0, 0, 0]),
    patch(40, [2, 0, 0, 0]),
    splice([0x4c, 0x49, 0x53, 0x54, 3, 0, 0, 0, 97, 98, 99, 0]),
    splice([0x4a, 0x55, 0x4e, 0x4b, 0, 0, 0, 0]),
  ];
  const seg = (n: number, f = 0) => [...buildWav(fmts[f]!, new Uint8Array(n).fill(n))];
  const concat = [[], [seg(2)], [seg(2), seg(4)], [seg(2), seg(4, 1)], [[1, 2, 3]]];

  return {
    buildWav: build,
    parseWav: buffers.map((b) => ({ in: [...b], out: outcome(() => parsed(b)) })),
    concatWav: concat.map((segs) => ({ in: segs, out: outcome(() => [...concatWav(segs.map((s) => new Uint8Array(s)))]) })),
  };
}
