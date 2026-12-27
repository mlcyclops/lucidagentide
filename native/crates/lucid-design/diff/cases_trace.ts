// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { traceRaster, type TraceOptions } from "../../../../harness/creator/design/trace.ts";
import { rng, type Case } from "./geom_rand.ts";

const R = rng(17);

/** A raster as a small palette and one index per pixel. */
interface Picture { width: number; height: number; palette: number[][]; px: number[] }

function picture(): Picture {
  const width = 1 + R.int(30), height = 1 + R.int(30);
  const noisy = R.int(5) === 0;
  const palette = Array.from({ length: noisy ? 40 : 2 + R.int(5) }, () =>
    [R.int(256), R.int(256), R.int(256), R.pick([255, 255, 255, 200, 128, 127, 0])]);
  const px = new Array<number>(width * height).fill(0);
  if (noisy) {
    for (let i = 0; i < px.length; i++) px[i] = R.int(palette.length);
  } else {
    // overlapping rectangles and discs: holes, nested holes, diagonal edges
    for (let shape = 0; shape < 2 + R.int(8); shape++) {
      const x = R.int(width), y = R.int(height), r = 1 + R.int(12), color = R.int(palette.length), disc = R.int(2) === 0;
      for (let v = 0; v < height; v++) {
        for (let u = 0; u < width; u++) {
          if (disc ? (u - x) ** 2 + (v - y) ** 2 <= r * r : Math.abs(u - x) <= r && Math.abs(v - y) <= r / 2) px[v * width + u] = color;
        }
      }
    }
  }
  return { width, height, palette, px };
}

export default function cases(): Record<string, Case[]> {
  const trace: Case[] = Array.from({ length: 90 }, () => {
    const p = picture();
    const opts: TraceOptions = {
      colors: R.pick([1, 2, 3, 4, 7.5, 16, 16, 64, 200]),
      minArea: R.pick([0, 0, 1, 4, 8.5, 20]),
      tolerance: R.pick([0, 0.01, 0.5, 1, 1, 3, 50]),
    };
    const rgba = new Uint8ClampedArray(p.px.flatMap((i) => p.palette[i]!));
    return { input: [p, opts], output: traceRaster({ width: p.width, height: p.height, rgba }, opts) };
  });
  return { trace };
}
