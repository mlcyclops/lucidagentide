// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as M from "../../../../harness/creator/design/mask.ts";
import type { BrushStroke, MaskData } from "../../../../harness/creator/design/types.ts";
import { rng, type Case } from "./geom_rand.ts";

const R = rng(19);

const plain = (m: MaskData) => ({ width: m.width, height: m.height, alpha: Array.from(m.alpha) });

/** Blobs of hard and soft coverage, sometimes noise. */
function mask(): MaskData {
  const width = R.int(20), height = R.int(20);
  const alpha = new Uint8Array(width * height);
  if (R.int(4) === 0) for (let i = 0; i < alpha.length; i++) alpha[i] = R.int(256);
  else {
    for (let shape = 0; shape < R.int(6); shape++) {
      const x = R.int(width + 1), y = R.int(height + 1), r = 1 + R.int(7), v = R.pick([255, 255, 200, 128, 127, 40, 0]);
      for (let j = 0; j < height; j++) for (let i = 0; i < width; i++) if (Math.abs(i - x) + Math.abs(j - y) / 2 <= r) alpha[j * width + i] = v;
    }
  }
  return { width, height, alpha };
}

function stroke(): BrushStroke {
  const n = R.pick([0, 1, 2, 3, 6]);
  const points = Array.from({ length: n }, () => (R.int(2) ? { x: R.num(-10, 40), y: R.num(-10, 40) } : { x: R.num(-10, 40), y: R.num(-10, 40), p: R.num(-0.5, 1.5) }));
  return { points, radius: R.pick([0.2, 1, 2.5, 4, 9, 30]), hardness: R.pick([-1, 0, 0.3, 0.8, 1, 2]), mode: R.pick(["add", "add", "subtract"] as const) };
}

export default function cases(): Record<string, Case[]> {
  const many = (n: number, f: () => Case): Case[] => Array.from({ length: n }, f);
  const stamp = many(120, () => {
    const m = mask(), s = stroke(), offX = R.num(-5, 5), offY = R.num(-5, 5);
    const before = plain(m);
    M.rasterizeStroke(m, s, offX, offY);
    return { input: [before, s, offX, offY], output: Array.from(m.alpha) };
  });
  const morph = many(60, () => {
    const m = mask(), feather = R.pick([0, 0.4, 1, 3, 7.5, 100]), grow = R.pick([-30, -3.4, -1, -0.5, 0, 0.5, 1, 2.5, 30]);
    return {
      input: [plain(m), feather, grow],
      output: [Array.from(M.featherMask(m, feather).alpha), Array.from(M.growShrinkMask(m, grow).alpha)],
    };
  });
  const measure = many(80, () => {
    const m = mask(), threshold = R.pick([0, 1, 128, 201, 255]);
    return { input: [plain(m), threshold], output: [M.maskBBox(m, threshold), M.maskArea(m, threshold), M.traceContours(m, threshold)] };
  });
  const simplify = many(50, () => {
    let x = 0, y = 0;
    const points = Array.from({ length: R.int(60) }, () => {
      x += R.int(4);
      y += R.int(5) - 2;
      return { x, y };
    });
    const tolerance = R.pick([0, 0.5, 1, 3, 100]);
    return { input: [points, tolerance], output: M.simplifyPolyline(points, tolerance) };
  });
  const prompts = many(80, () => {
    const strokes = Array.from({ length: R.int(5) }, stroke);
    const max = R.pick([0, 1, 3, 7, 20, 64]);
    return { input: [strokes, max], output: M.strokesToPrompts(strokes, max) };
  });
  const pixels = many(20, () => {
    const a = mask(), dx = R.int(9) - 4, dy = R.int(9) - 4;
    const width = R.int(10), height = R.int(10);
    const rgba = new Uint8ClampedArray(Array.from({ length: width * height * 4 }, () => R.int(256)));
    const b: MaskData = { width: a.width, height: a.height, alpha: a.alpha.map((v) => (v * 7 + 31) & 255) };
    return {
      input: [plain(a), plain(b), { width, height, rgba: Array.from(rgba) }, dx, dy],
      output: [
        Array.from(M.applyMask({ width, height, rgba }, a, dx, dy).rgba),
        Array.from(M.invertMask(a).alpha),
        ...(["add", "subtract", "intersect"] as const).map((op) => Array.from(M.combineMasks(a, b, op).alpha)),
      ],
    };
  });
  return { stamp, morph, measure, simplify, prompts, pixels };
}
