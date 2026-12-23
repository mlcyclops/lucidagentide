// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { boxBlur3, planResize, resampleLanczos3, unsharp } from "../../../../harness/creator/design/resample.ts";
import { hex, noise, raster } from "./export_util.ts";

export default function cases(): unknown {
  const resize = ([[13, 9, 29, 4], [13, 9, 5, 21], [32, 24, 7, 5], [3, 2, 17, 11], [1, 1, 6, 6], [40, 1, 3, 1]] as const).map(([sw, sh, w, h], i) => {
    const src = noise(sw, sh, 11 + i);
    return { src: raster(src), w, h, out: hex(resampleLanczos3(src, w, h).rgba) };
  });
  const sharpen = ([[1.0, 3], [0.35, 1], [2.5, 12], [-0.5, 4]] as const).map(([amount, radius], i) => {
    const src = noise(14, 11, 40 + i);
    return { src: raster(src), amount, radius, out: hex(unsharp(src, amount, radius).rgba) };
  });
  const blur = ([1, 4, 7.5, 100] as const).map((radius) => {
    const plane = Float32Array.from({ length: 9 * 7 }, (_, i) => (i * 97) % 251);
    const input = Array.from(plane);
    boxBlur3(plane, 9, 7, radius);
    return { w: 9, h: 7, radius, input, out: Array.from(plane) };
  });
  const sizes = [1, 3, 7, 500, 999, 1000, 4096, 65535];
  const asks = [undefined, 0.2, 0.5, 1, 2.5, 333, 1000.5, 65535, 70000];
  const plan: unknown[] = [];
  for (const srcW of sizes) for (const srcH of [1, 500, 65535]) for (const v of asks) for (const keepAspect of [true, false]) {
    for (const req of [{ width: v, keepAspect }, { height: v, keepAspect }, { width: v, height: 40, keepAspect }, { scale: v, keepAspect }]) {
      const got = planResize(srcW, srcH, req);
      plan.push([srcW, srcH, req.width ?? null, ("height" in req ? req.height : null) ?? null, ("scale" in req ? req.scale : null) ?? null, keepAspect, "error" in got ? got.error : [got.width, got.height]]);
    }
  }
  return { resize, sharpen, blur, plan };
}
