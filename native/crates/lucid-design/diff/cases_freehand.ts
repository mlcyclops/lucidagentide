// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as F from "../../../../harness/creator/design/freehand.ts";
import { rng, type Case } from "./geom_rand.ts";

const R = rng(13);
const r3 = (v: number): number => Math.round(v * 1000) / 1000;

function points(): F.StrokeInputPoint[] {
  const n = R.pick([1, 2, 2, 3, 5, 12, 24]);
  let x = R.num(-30, 30), y = R.num(-30, 30);
  const step = R.pick([0.5, 4, 25]);
  const out: F.StrokeInputPoint[] = [];
  for (let i = 0; i < n; i++) {
    // turn back now and then, for the sharp corner caps
    const back = R.int(9) === 0 ? -3 : 1;
    x = r3(x + back * R.num(0, step));
    y = r3(y + R.num(-step, step) / 3);
    const kind = R.int(4);
    if (kind === 0) out.push([x, y]);
    else if (kind === 1) out.push([x, y, R.num(-0.2, 1.2)]);
    else if (kind === 2) out.push({ x, y });
    else out.push({ x, y, pressure: R.num(0, 1) });
    if (R.int(10) === 0) out.push([x, y]);
  }
  return out;
}

function end(): { cap?: boolean; taper?: number | boolean } {
  return R.pick([{}, {}, { cap: false }, { taper: true }, { taper: false }, { taper: 0 }, { taper: 40 }, { cap: false, taper: 7.5 }]);
}

function options(): F.StrokeOptions {
  return {
    size: R.pick([0, 0.5, 4, 16, 16, 48]),
    thinning: R.pick([-0.5, 0, 0.5, 0.5, 1]),
    smoothing: R.pick([0, 0.5, 1]),
    streamline: R.pick([0, 0.5, 1]),
    simulatePressure: R.int(2) === 0,
    start: end(),
    end: end(),
    last: R.int(2) === 0,
  };
}

export default function cases(): Record<string, Case[]> {
  const drawn = Array.from({ length: 70 }, () => [points(), options()] as const);
  const stroke: Case[] = drawn.map(([p, o]) => ({ input: [p, o], output: F.getStrokePoints(p, o) }));
  const outline: Case[] = drawn.map(([p, o]) => ({ input: [p, o], output: F.getStroke(p, o) }));
  const toPath: Case[] = drawn.slice(0, 20).map(([p, o]) => {
    const points = JSON.parse(JSON.stringify(F.getStroke(p, o), (_, v) => (typeof v === "number" ? r3(v) : v))) as number[][];
    return { input: points, output: F.strokeToPath(points) };
  });
  return { stroke, outline, toPath };
}
