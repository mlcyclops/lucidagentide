// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// The GIF encoder is deterministic and holds no platform compressor: the bytes must match exactly.
import { encodeAnimatedGif, quantizeRgba } from "../../../../harness/creator/design/gif.ts";
import type { RasterData } from "../../../../harness/creator/design/types.ts";
import { hex, noise, raster } from "./export_util.ts";

/** A gradient with far more than 256 colors and, with `hole`, a transparent square. */
function ramp(w: number, h: number, shift: number, hole = false): RasterData {
  const rgba = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const clear = hole && x >= shift % w && x < (shift % w) + w / 3 && y < h / 2;
    rgba.set([(x * 7 + shift) & 255, (y * 11) & 255, ((x + y) * 5) & 255, clear ? 0 : 255], (y * w + x) * 4);
  }
  return { width: w, height: h, rgba };
}

/** At most `n` colors, so the palette is exact. */
function few(w: number, h: number, seed: number, n: number): RasterData {
  const r = noise(w, h, seed, "holes");
  for (let i = 0; i < r.rgba.length; i += 4) {
    const c = r.rgba[i]! % n;
    r.rgba.set([c * 3, c, 255 - c, r.rgba[i + 3]!], i);
  }
  return r;
}

export default function cases(): unknown {
  const sets: Record<string, RasterData[]> = {
    ramps: [ramp(40, 31, 0), ramp(40, 31, 13), ramp(40, 31, 13), ramp(40, 31, 200)],
    holes: [ramp(24, 18, 0, true), ramp(24, 18, 5, true), ramp(24, 18, 9, false), ramp(24, 18, 14, true)],
    opaqueThenClear: [ramp(12, 9, 0), ramp(12, 9, 2, true), ramp(12, 9, 2, true), few(12, 9, 4, 5)],
    exact: [few(17, 13, 2, 9), few(17, 13, 3, 9), few(17, 13, 3, 9)],
    full: [few(64, 40, 5, 256), few(64, 40, 6, 200)],
    // Long enough to fill the 4096-entry LZW table and reset it.
    noisy: [noise(90, 90, 8, "opaque")],
    clear: [few(3, 3, 1, 1), { width: 3, height: 3, rgba: new Uint8ClampedArray(36) }, few(3, 3, 9, 2)],
    one: [few(1, 1, 7, 3)],
  };
  const encodes = [];
  for (const [name, frames] of Object.entries(sets)) {
    for (const dither of ["none", "bayer4", "floyd-steinberg"] as const) {
      for (const palette of ["global", "per-frame"] as const) {
        // The large sets are about size (table resets), not modes.
        if ((name === "noisy" || name === "full") && (dither === "bayer4" || palette === "per-frame")) continue;
        const delays = frames.map((_, i) => [100, 5, 33.4, 70][i % 4]!);
        const gif = encodeAnimatedGif(frames, { delayMs: delays, loop: 2, dither, palette });
        encodes.push({ name, dither, palette, delays, gif: hex(gif) });
      }
    }
  }
  const quantize = [2, 3, 4, 16, 100, 255, 256].flatMap((maxColors) =>
    ([["ramps", 128], ["holes", 128], ["full", 0], ["exact", 300]] as const).map(([name, below]) => {
      const q = quantizeRgba(sets[name]!.map((f) => f.rgba), maxColors, below);
      return { name, maxColors, below, palette: hex(q.palette), colors: q.colors, transparent: q.transparentIndex, exact: q.exact };
    }));
  const frames = Object.fromEntries(Object.entries(sets).map(([k, v]) => [k, v.map(raster)]));
  return { frames, encodes, quantize };
}
