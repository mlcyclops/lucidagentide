// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Composites of seeded random rasters in every mode: the bytes must match exactly.
import { compositeInto } from "../../../../harness/creator/design/blend.ts";
import { BLEND_MODES } from "../../../../harness/creator/design/types.ts";

export default function cases(): unknown {
  let seed = 7;
  const byte = (): number => {
    seed = (Math.imul(seed, 48271) >>> 0) % 0x7fffffff;
    const v = (seed >>> 8) & 0xff;
    // Weigh the extremes, where the branches are.
    return v < 40 ? 0 : v > 215 ? 255 : v;
  };
  const bytes = (n: number): number[] => Array.from({ length: n }, byte);
  return BLEND_MODES.map((blend, i) => {
    const dst = bytes(6 * 5 * 4), src = bytes(5 * 4 * 4), mask = bytes(4 * 4);
    const opts = { blend, opacity: i % 3 === 0 ? 1 : byte() / 255, dx: (i % 4) - 1, dy: (i % 3) - 1, maskDx: i % 2, maskDy: (i % 3) - 1 };
    const run = (masked: boolean): number[] => {
      const d = { width: 6, height: 5, rgba: new Uint8ClampedArray(dst) };
      compositeInto(d, { width: 5, height: 4, rgba: new Uint8ClampedArray(src) }, { ...opts, mask: masked ? { width: 4, height: 4, alpha: new Uint8Array(mask) } : undefined });
      return Array.from(d.rgba);
    };
    return { ...opts, dst, src, mask, plain: run(false), masked: run(true) };
  });
}
