// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Curves, track sampling, layer state, frame times and matrices.
import { easeFn, frameTimes, layerMatrix, layerStateAt } from "../../../../harness/creator/design/anim.ts";
import { validateDoc } from "../../../../harness/creator/design/doc.ts";
import type { Ease, Timeline } from "../../../../harness/creator/design/types.ts";

const eases: Ease[] = ["linear", "hold", "ease", "ease-in", "ease-out", "ease-in-out", { cubic: [0.3, -0.6, 0.7, 1.6] }, { cubic: [1, 0, 0, 1] },
  { cubic: [0, 10, 1, -10] }, { cubic: [0.5, 0.5, 0.5, 0.5] }, { cubic: [0, 1, 0, 1] }];
const times = [-1, 0, 1e-9, 0.001, 0.05, 0.1, 0.25, 1 / 3, 0.5, 0.6180339887, 0.75, 0.9, 0.999, 1, 2];

const layer = { id: "a", name: "a", kind: "raster", width: 10, height: 10, visible: true, locked: false, opacity: 0.5, blend: "normal", x: 5.5, y: -6, scale: 1.5, rotation: 33, anchorX: 5, anchorY: 7 };
const key = (t: number, v: number, ease: Ease) => ({ t, v, ease });
const raw = {
  version: 1, id: "d", name: "n", width: 100, height: 100, background: null, layers: { a: layer }, order: ["a"], masks: {}, hints: [],
  timeline: { fps: 29.97, durationMs: 4000, loop: true, tracks: ["x", "y", "scale", "rotation", "opacity"].map((prop, i) => ({
    layerId: "a", prop, keys: [key(100, prop === "opacity" ? 0.2 : i, eases[i + 1]!), key(900, prop === "opacity" ? 1 : 200 - i, eases[i + 6]!), key(2500.5, prop === "opacity" ? 0 : 7.25, "ease")],
  })) },
};

export default function cases(): unknown {
  const v = validateDoc(raw);
  if (!v.ok) throw new Error(v.error);
  const still = { ...v.doc, timeline: { ...v.doc.timeline, loop: false } };
  const at = [-4100, -1, 0, 99, 100, 101.5, 500, 899.999, 900, 1700, 2500.5, 3999, 4000, 4001, 12345.678];
  const timelines = [[30, 0], [30, 1], [30, 1000], [29.97, 1001], [1, 999], [120, 3_600_000], [0.5, 2000], [500, 100], [24, 41.666666666666664], [10, 100.0000001]];
  return {
    ease: eases.map((ease) => ({ ease, out: times.map((t) => [t, easeFn(ease)(t)]) })),
    raw,
    states: at.map((t) => ({ t, looping: layerStateAt(v.doc, "a", t), still: layerStateAt(still, "a", t), matrix: layerMatrix(v.doc.layers.a!, layerStateAt(v.doc, "a", t)) })),
    matrix: layerMatrix(v.doc.layers.a!),
    frames: timelines.map(([fps, durationMs]) => {
      const out = frameTimes({ fps: fps!, durationMs: durationMs!, loop: false, tracks: [] } as Timeline);
      return { fps, durationMs, count: out.length, last: out[out.length - 1] };
    }),
  };
}
