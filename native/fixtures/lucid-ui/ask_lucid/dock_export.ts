// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes dock_golden.json from the TypeScript spec (desktop/renderer/dock.ts, dock_genie.ts).
// Regenerate from the repo root: bun native/fixtures/lucid-ui/ask_lucid/dock_export.ts
// The Rust test native/crates/lucid-ui/tests/ask_lucid_dock.rs replays every case.

import { writeFileSync } from "node:fs";
import {
  clampBottom, clampFloat, clampRight, defaultFloat, moveFloat, normalizeDockState, pageZoom, parseDockState,
  placeFloat, reservedInside, reservesSpace, resizeFloat, serializeDockState, settleRows, snapZone,
  type DockMode, type Rect, type Viewport,
} from "../../../../desktop/renderer/dock.ts";
import { genieAllowed, genieFrames, type Box } from "../../../../desktop/renderer/dock_genie.ts";

type Case = { fn: string; args: unknown[]; out: unknown };
const cases: Case[] = [];
const add = (fn: string, args: unknown[], out: unknown): void => { cases.push({ fn, args, out: out === undefined ? null : out }); };

const vps: Viewport[] = [
  { w: 1440, h: 900 }, { w: 1920, h: 1080 }, { w: 1000, h: 600 }, { w: 800, h: 500 },
  { w: 300, h: 200 }, { w: 100, h: 50 }, { w: 0, h: 0 }, { w: 899, h: 559 }, { w: 900, h: 560 },
];
const vals: unknown[] = [null, "abc", true, 0, -10, -0.5, 100, 199.5, 200, 320, 419.5, 420.6, 500.5, 630, 760, 761, 2000, 1e9, 1e400];

for (const vp of vps) for (const v of vals) { add("clampRight", [v, vp], clampRight(v, vp)); add("clampBottom", [v, vp], clampBottom(v, vp)); }

const rects: unknown[] = [
  null, {}, { x: 10 }, { y: 10 }, { x: -50, y: -50, w: 100, h: 100 }, { x: 5000, y: 5000, w: 5000, h: 5000 },
  { x: "a", y: null, w: null, h: "b" }, { x: 100.5, y: 200.5, w: 400.5, h: 300.5 }, { x: 0.5, y: -0.5, w: 319.5, h: 259.5 },
];
for (const vp of vps) for (const r of rects) add("clampFloat", [r, vp], clampFloat(r as never, vp));

const frees: Rect[] = [
  { x: 0, y: 40, w: 1440, h: 760 }, { x: 0, y: 40, w: 1100, h: 300 }, { x: 0, y: 40, w: 200, h: 100 },
  { x: 50, y: 30, w: 700, h: 470 }, { x: 0, y: 0, w: 0, h: 0 }, { x: 10.5, y: 20.25, w: 333.3, h: 277.7 },
];
for (const vp of vps) for (const f of frees) {
  add("defaultFloat", [f, vp], defaultFloat(f, vp));
  add("defaultFloat", [f, vp, 8], defaultFloat(f, vp, 8));
  for (const ext of [vp.h, vp.h - 100, 300, 120]) for (const minH of [200, 260, 400, 700]) {
    add("placeFloat", [f, ext, vp, minH], placeFloat(f, ext, vp, minH));
  }
  add("placeFloat", [f, vp.h, vp, 300, 4], placeFloat(f, vp.h, vp, 300, 4));
}

const r0: Rect = { x: 100, y: 100, w: 420, h: 400 };
const rowSets: { t: number; b: number }[][] = [
  [], [{ t: 100, b: 200 }], [{ t: 100, b: 200 }, { t: 210, b: 330 }], [{ t: 300, b: 520 }],
  [{ t: 400, b: 410 }, { t: 410, b: 600 }], [{ t: 499.6, b: 600 }], [{ t: 499.4, b: 500.6 }], [{ t: 200, b: 300 }, { t: 320, b: 480.4 }, { t: 490, b: 700 }],
];
for (const rows of rowSets) for (const logBottom of [500, 480.5]) for (const maxBottom of [520, 900]) for (const minH of [100, 390]) {
  add("settleRows", [r0, rows, logBottom, 12, maxBottom, minH], settleRows(r0, rows, logBottom, 12, maxBottom, minH));
}

const raws: unknown[] = [
  null, 5, "right", [], {}, { mode: "bottom" }, { mode: "floating", minimized: true }, { mode: "left" }, { mode: 3 },
  { minimized: "true" }, { minimized: 1 }, { w: 600, hb: 400 }, { w: "x", hb: null }, { w: 5000, hb: 5000 },
  { fx: 10, fy: 10, fw: 400, fh: 500 }, { fx: 10, fy: 10, fw: 400, fh: 500, fp: false }, { fx: 10, fy: 10, fw: 400, fh: 500, fp: true },
  { fx: 10, fy: 10, fw: 400, fh: 500, fp: null }, { fp: true }, { fp: "yes" }, { fw: 420 }, { fx: 996, fy: 170, fw: 420, fh: 560 },
  { fx: 1000, fy: 170 }, { fx: 991 }, { fx: 990 }, { fx: "10", fy: "10" }, { fx: null, fy: null, fw: null, fh: null },
  { v: 1, mode: "floating", minimized: false, w: 420, hb: 320, fx: 200, fy: 100, fw: 500, fh: 400, fp: true },
];
for (const vp of vps) for (const raw of raws) {
  const s = normalizeDockState(raw, vp);
  add("normalizeDockState", [raw, vp], s);
  add("serializeDockState", [s], serializeDockState(s));
}

const texts: (string | null)[] = [
  null, "", "not json", "{", "{}", "null", "[1,2]", "\"right\"", "42", " { \"mode\" : \"bottom\" } ",
  "{\"mode\":\"floating\",\"fx\":12,\"fy\":34,\"fw\":500,\"fh\":400}", "{\"mode\":\"right\",\"mode\":\"bottom\"}",
  "{\"mode\":\"b\\u006fttom\",\"w\":5.5e2}", "{\"w\":-1E1,\"hb\":1e400}", "{\"w\":01}", "{\"w\":1.}", "{\"w\":.5}", "{\"w\":+1}",
  "{\"mode\":\"bottom\",}", "{'mode':'bottom'}", "{\"a\":[1,{\"b\":null}],\"minimized\":true}", "{\"mode\":\"bottom\"} x",
  "{\"s\":\"\\ud83d\\ude00\\n\\t\\\"\\\\\\/\"}", "{\"s\":\"\\x\"}", "{\"s\":\"tab\there\"}", "\t\n\r {}",
  "{\"v\":1,\"mode\":\"floating\",\"minimized\":false,\"w\":420,\"hb\":320,\"fx\":200,\"fy\":100,\"fw\":500,\"fh\":400,\"fp\":true}",
];
for (const vp of [vps[0]!, vps[4]!]) for (const t of texts) add("parseDockState", [t, vp], parseDockState(t, vp));

for (const vp of vps) {
  const pts: [number, number][] = [
    [vp.w, vp.h], [vp.w - 48, vp.h - 48], [vp.w - 49, vp.h - 48], [vp.w - 48, vp.h - 49], [vp.w - 10, vp.h - 20], [vp.w - 20, vp.h - 10],
    [vp.w - 10, vp.h - 10], [vp.w / 2, vp.h / 2], [vp.w - 48, 0], [0, vp.h - 48], [vp.w + 10, vp.h + 50], [0, 0],
  ];
  for (const [px, py] of pts) {
    add("snapZone", [px, py, vp], snapZone(px, py, vp));
    add("snapZone", [px, py, vp, 10], snapZone(px, py, vp, 10));
  }
}

const dirs = ["n", "s", "e", "w", "ne", "nw", "se", "sw", "", "xyz", "news"];
const deltas: [number, number][] = [[0, 0], [30, 40], [-30, -40], [5000, 5000], [-5000, -5000], [10.4, -10.6], [0.5, 0.5]];
const frs: Rect[] = [{ x: 200, y: 100, w: 420, h: 560 }, { x: 0, y: 0, w: 320, h: 260 }, { x: 10.5, y: 20.5, w: 400.25, h: 300.75 }];
for (const vp of [vps[0]!, vps[3]!, vps[4]!]) for (const r of frs) for (const d of dirs) for (const [dx, dy] of deltas) {
  add("resizeFloat", [r, d, dx, dy, vp], resizeFloat(r, d, dx, dy, vp));
}
for (const vp of vps) for (const r of frs) for (const [dx, dy] of deltas) add("moveFloat", [r, dx, dy, vp], moveFloat(r, dx, dy, vp));

for (const vp of vps) for (const m of ["right", "bottom", "floating"] as DockMode[]) for (const shown of [true, false]) {
  add("reservesSpace", [m, shown, vp], reservesSpace(m, shown, vp));
}

const zooms: (string | null)[] = [
  null, "", "1", "1.25", "0", "-1", "abc", "  2.5x", "Infinity", "-Infinity", "+Infinity", "1e2", ".5", "+3", "-.5e1", "1e", "1e+", "1.", "NaN",
  "0.0001", "\n\t 3", "1.5.5", "2e-2px", "e5", ".", "-", "1E400", "\u00a01.5", "\u20281.5", "5e-324",
];
for (const z of zooms) add("pageZoom", [z], pageZoom(z));
for (const px of [0, 1, 420, 333.33, 1001, -50, -0.25, -0.05, 0.25]) for (const z of [1, 1.25, 0.8, 0, -1, 3]) add("reservedInside", [px, z], reservedInside(px, z));

const loads: unknown[] = [null, { cpuPct: null, memPct: null }, { cpuPct: 80, memPct: 10 }, { cpuPct: 10, memPct: 97 }, { cpuPct: 79, memPct: 79 }, { cpuPct: 79.99, memPct: null }];
for (const l of loads) for (const rm of [false, true]) add("genieAllowed", [l, rm], genieAllowed(l as never, rm));

const boxes: Box[] = [
  { left: 300, top: 40, width: 900, height: 600 }, { left: 1320, top: 870, width: 90, height: 24 }, { left: 0, top: 0, width: 0, height: 10 },
  { left: 0, top: 0, width: 10, height: 0.5 }, { left: -100, top: 500, width: 2000, height: 30 }, { left: 310.3, top: 41.7, width: 333.3, height: 222.2 },
  { left: 300, top: 800, width: 1, height: 1 }, { left: 50, top: 900, width: 60, height: 20 },
];
for (const a of boxes) for (const b of boxes) add("genieFrames", [a, b], genieFrames(a, b));

writeFileSync(new URL("./dock_golden.json", import.meta.url), `{"cases":[\n${cases.map((c) => JSON.stringify(c)).join(",\n")}\n]}\n`);
console.log(`wrote ${cases.length} cases`);
