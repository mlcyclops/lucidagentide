// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Seeded generator so the fuzzed cases are the same on every run.
export interface Prng { below: (n: number) => number; pick: <T>(all: readonly T[]) => T; many: <T>(all: readonly T[], max: number) => T[] }

export function prng(seed: number): Prng {
  let s = seed >>> 0 || 1;
  const below = (n: number): number => {
    s ^= s << 13; s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5; s >>>= 0;
    return s % n;
  };
  const pick = <T>(all: readonly T[]): T => all[below(all.length)]!;
  const many = <T>(all: readonly T[], max: number): T[] => Array.from({ length: below(max + 1) }, () => pick(all));
  return { below, pick, many };
}
