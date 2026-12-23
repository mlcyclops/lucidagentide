// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Seeded inputs for the geom differential cases. Numbers keep at most 3 decimals so serde_json reads
// them back bit for bit.

export type Case = { input: unknown; output: unknown };

export function rng(seed: number): { next(): number; num(lo: number, hi: number): number; int(n: number): number; pick<T>(xs: readonly T[]): T } {
  let s = seed % 2147483646 || 1;
  const next = (): number => { s = (s * 48271) % 2147483647; return (s - 1) / 2147483646; };
  return {
    next,
    num: (lo, hi) => Math.round((lo + next() * (hi - lo)) * 1000) / 1000,
    int: (n) => Math.floor(next() * n),
    pick: (xs) => xs[Math.floor(next() * xs.length)]!,
  };
}
