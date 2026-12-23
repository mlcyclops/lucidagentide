// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Shared by the diff/cases_*.ts files.

/** A non-finite or negative-zero number, which JSON cannot carry (see gen.ts). */
export const enc = (x: number): unknown => Number.isNaN(x) ? { $: "NaN" } : x === Infinity ? { $: "Infinity" } : x === -Infinity ? { $: "-Infinity" } : Object.is(x, -0) ? { $: "-0" } : x;

/** `count` strings of 0..11 pieces, the same on every run. */
export function words(seed: number, count: number, pieces: string[]): string[] {
  let s = seed;
  const next = (n: number) => { s = (Math.imul(s, 1103515245) + 12345) >>> 0; return (s >>> 16) % n; };
  return Array.from({ length: count }, () => Array.from({ length: next(12) }, () => pieces[next(pieces.length)]!).join(""));
}
