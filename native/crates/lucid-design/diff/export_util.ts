// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Shared inputs of the export differential cases.
import type { RasterData } from "../../../../harness/creator/design/types.ts";

export const hex = (b: Uint8Array | Uint8ClampedArray): string => Buffer.from(b.buffer, b.byteOffset, b.byteLength).toString("hex");

/** Seeded xorshift raster: noise, flat runs, and (with `alpha`) varying transparency. */
export function noise(width: number, height: number, seed: number, alpha: "opaque" | "mixed" | "holes" = "mixed"): RasterData {
  const rgba = new Uint8ClampedArray(width * height * 4);
  let s = seed >>> 0 || 1;
  for (let i = 0; i < rgba.length; i++) {
    s ^= s << 13; s >>>= 0; s ^= s >>> 17; s ^= s << 5; s >>>= 0;
    rgba[i] = s & 0xFF;
    if (i % 4 !== 3) continue;
    if (alpha === "opaque" || (s & 0x300) === 0) rgba[i] = 255;
    else if (alpha === "holes") rgba[i] = (s & 0x400) === 0 ? 0 : 255;
  }
  return { width, height, rgba };
}

export const raster = (r: RasterData) => ({ width: r.width, height: r.height, rgba: hex(r.rgba) });
