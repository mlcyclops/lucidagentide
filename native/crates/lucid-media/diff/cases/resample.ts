// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for resample (see tests/differential.rs).
import { pcm16ToMonoFloat, resampleLinearPcm } from "../../../../../harness/voice/resample.ts";

export default function cases(): Record<string, unknown[]> {
  // Deterministic pseudo-signal: a fixed integer recurrence, in [-1, 1).
  const signal = (n: number) => { let s = 12345; return Array.from({ length: n }, () => { s = (s * 1103 + 12345) % 65536; return Math.fround(s / 32768 - 1); }); };
  const rates: [number, number, number][] = [
    [0, 48000, 16000], [1, 48000, 16000], [7, 16000, 16000], [60, 24000, 16000], [90, 48000, 16000],
    [44, 44100, 16000], [20, 8000, 16000], [3, 16000, 1000], [5, 8000, 44100], [33, 22050, 16000],
  ];
  const bytes = Array.from({ length: 41 }, (_, i) => (i * 97 + 13) % 256);
  return {
    resampleLinearPcm: rates.map(([n, from, to]) => {
      const input = signal(n);
      return { in: { input, from, to }, out: [...resampleLinearPcm(new Float32Array(input), from, to)] };
    }),
    pcm16ToMonoFloat: [1, 2, 3, 7].map((channels) => ({ in: { data: bytes, channels }, out: [...pcm16ToMonoFloat(new Uint8Array(bytes), channels)] })),
  };
}
