// Differential cases for preview_snapshot: imports the original TS and records inputs plus outputs.
// Non-JSON numbers are tagged: {"$num":"NaN"|"Infinity"|"-Infinity"|"-0"}.
import { fitWithin, MAX_SNAPSHOT_EDGE, penWidthFor, toNormPoint } from "../../../../desktop/collab/preview_snapshot.ts";

const enc = (n: number): unknown =>
  Number.isNaN(n) ? { $num: "NaN" } : n === Infinity ? { $num: "Infinity" } : n === -Infinity ? { $num: "-Infinity" }
    : Object.is(n, -0) ? { $num: "-0" } : n;
const encObj = (o: Record<string, number>): Record<string, unknown> => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, enc(v)]));

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  out.push({ fn: "MAX_SNAPSHOT_EDGE", input: null, output: MAX_SNAPSHOT_EDGE });
  for (const [w, h, max] of [
    [800, 600, 1280], [1280, 720, 1280], [2560, 1440, 1280], [1440, 2560, 1280], [1000, 333, 500], [0, 100, 1280],
    [100, -1, 1280], [100, 100, 0], [4000, 2000, 1280], [800.4, 600.5, 1280], [1e9, 1, 1280], [1, 1e9, 1280],
    [NaN, 100, 1280], [100, 100, NaN], [Infinity, 100, 1280], [100, 100, Infinity], [3, 3, 2], [2.5, 0.5, 1280],
    [1281, 1281, 1280], [0.4, 0.4, 1280], [5, 3, 0.5], [-0, 5, 5],
  ]) out.push({ fn: "fitWithin", input: [enc(w!), enc(h!), enc(max!)], output: encObj(fitWithin(w!, h!, max!)) });
  for (const [x, y, rect] of [
    [100, 50, { left: 100, top: 50, width: 200, height: 100 }],
    [300, 150, { left: 100, top: 50, width: 200, height: 100 }],
    [200, 100, { left: 100, top: 50, width: 200, height: 100 }],
    [50, 20, { left: 100, top: 50, width: 200, height: 100 }],
    [999, 999, { left: 100, top: 50, width: 200, height: 100 }],
    [10, 10, { left: 0, top: 0, width: 0, height: 0 }],
    [10, 10, { left: 0, top: 0, width: -5, height: 10 }],
    [133, 77, { left: 100, top: 50, width: 200, height: 100 }],
    [NaN, 5, { left: 0, top: 0, width: 10, height: 10 }],
    [5, 5, { left: 0, top: 0, width: NaN, height: Infinity }],
    [Infinity, -Infinity, { left: 0, top: 0, width: 10, height: 10 }],
    [0.1, 0.2, { left: 0, top: 0, width: 0.3, height: 0.3 }],
  ] as [number, number, Record<string, number>][]) {
    out.push({ fn: "toNormPoint", input: [enc(x), enc(y), encObj(rect)], output: encObj(toNormPoint(x, y, rect as never)) });
  }
  for (const w of [100, 1280, 2560, 0, -100, 550, 770, 1100, 659.99, 1e12, NaN, Infinity, -Infinity]) {
    out.push({ fn: "penWidthFor", input: enc(w), output: enc(penWidthFor(w)) });
  }
  return out;
}
