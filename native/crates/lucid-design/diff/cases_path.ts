// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as P from "../../../../harness/creator/design/path.ts";
import type { PathCmd } from "../../../../harness/creator/design/types.ts";
import { rng, type Case } from "./geom_rand.ts";

const R = rng(7);

function num(): string {
  const v = R.num(-200, 200);
  return R.int(12) === 0 ? `${v}e${R.int(3) - 1}` : String(v);
}

function command(): string {
  const letter = R.pick([..."MmLlHhVvCcSsQqTtAaZz"]);
  const argc: Record<string, number> = { m: 2, l: 2, t: 2, h: 1, v: 1, c: 6, s: 4, q: 4, a: 7, z: 0 };
  const groups = 1 + (R.int(4) === 0 ? 1 : 0);
  const args: string[] = [];
  for (let g = 0; g < groups; g++) {
    for (let a = 0; a < argc[letter.toLowerCase()]!; a++) {
      if (letter.toLowerCase() === "a" && (a === 3 || a === 4)) args.push(String(R.int(2)));
      else if (letter.toLowerCase() === "a" && a < 2) args.push(String(R.int(6) === 0 ? 0 : R.num(0, 80)));
      else args.push(num());
    }
  }
  return letter + args.join(R.pick([" ", ",", " , "]));
}

function pathString(): string {
  let d = `M${num()} ${num()}`;
  const n = R.int(14);
  for (let i = 0; i < n; i++) d += R.pick(["", " ", "\n"]) + command();
  // one in five is damaged at a random place
  if (R.int(5) === 0) {
    const at = R.int(d.length + 1);
    d = d.slice(0, at) + R.pick(["", "x", ",", "-", "e", ".", "2", "M", " "]) + d.slice(at + R.int(3));
  }
  return d;
}

const round3 = (_: string, v: unknown): unknown => (typeof v === "number" ? Math.round(v * 1000) / 1000 : v);

export default function cases(): Record<string, Case[]> {
  const fixed = [
    "", "   ", "M0 0", "m10 10 h5 v5 H0 V0 l1 1 c1 0 2 1 2 2 s1 2 3 3 q1 1 2 0 t2 0 z",
    "M.5.5L-1-2l1e1-2E-1", "M0 0 A50 50 0 0 1 100 0", "M0 0 A25 40 30 1 0 50 -10", "M0 0 a1 1 0 00 1 1",
    "M0 0 A1 1 0 0 1 100 0", "M0 0 A0 5 0 0 1 10 10", "M3 3 A5 5 0 0 1 3 3", "M0 0 A10 20 -400 1 1 5 5",
    "M0 0 A1e200 1e200 0 0 1 1 1", "M 10", "L 1 2", "M 1 2 X", "M 1e999 2", "M --1 2", "M 1 2,", "M,1 2",
    "M1 2 Z 3", "M 0 0 A 1 1 0 2 0 5 5", "M1 2e", "M1e308 0 l1e308 0", "M1 1 T2 2 S3 3 4 4", "M0 0z z",
  ];
  const strings = [...fixed, ...Array.from({ length: 220 }, pathString)];
  const parse: Case[] = strings.map((d) => ({ input: d, output: P.parsePathData(d) }));
  const good: PathCmd[][] = parse.flatMap((c) => {
    const r = c.output as P.PathParseResult;
    // inputs are rounded so serde_json reads them back exactly
    return r.ok && r.cmds.length > 0 ? [JSON.parse(JSON.stringify(r.cmds, round3)) as PathCmd[]] : [];
  });

  const serialize: Case[] = good.map((cmds, i) => {
    const precision = [0, 1, 2, 3, 3, 6, 25][i % 7]!;
    return { input: [cmds, precision], output: P.serializePath(cmds, precision) };
  });
  const bbox: Case[] = good.map((cmds) => ({ input: cmds, output: P.pathBBox(cmds) }));
  const transform: Case[] = good.slice(0, 60).map((cmds) => {
    const m = Array.from({ length: 6 }, () => R.num(-3, 3)) as P.Matrix2D;
    return { input: [cmds, m], output: P.transformPath(cmds, m) };
  });
  const ties = [0.125, -0.125, 2.5, -2.5, 9.5, 99.9375, 1.005, 0.5, -0.5, 1.5, 1125899906842624.2,
    1e21, -1.5e22, 123456789012345680000, -0.0004, 4503599627370495.5, 1.45, 8.345];
  const format: Case[] = [];
  for (const v of [...ties, ...Array.from({ length: 200 }, () => R.int(2) ? R.int(100000) / 64 : R.num(-1e4, 1e4))]) {
    for (const p of [0, 1, 2, 3, 20]) format.push({ input: [String(v), p], output: P.formatPathNumber(v, p) });
  }
  return { parse, serialize, bbox, transform, format };
}
