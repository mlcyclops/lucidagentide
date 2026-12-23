// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { fitBezier } from "../../../../harness/creator/design/fit.ts";
import { rng, type Case } from "./geom_rand.ts";

const R = rng(11);
type P = [number, number];
const r3 = (v: number): number => Math.round(v * 1000) / 1000;

/** A random walk, a noisy arc, a polyline with corners or a wave, sometimes with repeated points. */
function polyline(): P[] {
  const n = 2 + R.int(R.int(8) === 0 ? 200 : 40);
  const shape = R.int(4);
  let x = R.num(-50, 50), y = R.num(-50, 50);
  const radius = R.num(5, 200);
  const out: P[] = [];
  for (let i = 0; i < n; i++) {
    if (shape === 0) { x = r3(x + R.num(-6, 6)); y = r3(y + R.num(-6, 6)); }
    else if (shape === 1) { const a = (i / n) * 5; x = r3(radius * Math.cos(a) + R.num(-1, 1)); y = r3(radius * Math.sin(a)); }
    else if (shape === 2) { if (Math.floor(i / 7) % 2) x = r3(x + 4); else y = r3(y + 4); }
    else { x = i * 3; y = r3(radius * Math.sin(i / 6)); }
    out.push([x, y]);
    if (R.int(20) === 0) out.push([x, y]);
  }
  // a stroke that returns to where it was: coincident neighbours at a split
  if (R.int(6) === 0) out.push(...out.slice().reverse());
  return out;
}

export default function cases(): Record<string, Case[]> {
  const fixed: [P[], number][] = [
    [[], 1], [[[1, 1]], 1], [[[0, 0], [30, 0]], 1], [[[0, 0], [10, 0], [0, 0]], 0],
    [[[0, 0], [10, 10], [20, 0], [10, 10], [0, 0]], 0.5], [[[0, 0], [1, 0], [2, 0], [3, 0]], 4],
    [Array.from({ length: 121 }, (_, i): P => [r3(200 + 100 * Math.cos(i / 25)), r3(200 + 100 * Math.sin(i / 25))]), 0.25],
  ];
  const random = Array.from({ length: 45 }, (): [P[], number] => [polyline(), R.pick([0, 0.01, 0.25, 1, 4, 25, 400])]);
  const fit: Case[] = [...fixed, ...random].map(([points, error]) => ({ input: [points, error], output: fitBezier(points, error) }));
  return { fit };
}
