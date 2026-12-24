// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/fleet_resources.ts:
//   bun native/crates/lucid-workspace/diff/cases_fleet_resources.ts

import { desktop, emit, rec } from "./lib.ts";

const fr = await import(desktop("fleet_resources"));

let seed = 187;
const next = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
const pick = <T>(xs: T[]): T => xs[next(xs.length)]!;

// Long hot runs with rare dips, clock jumps and gaps, pushed one by one.
const runs = [];
for (let i = 0; i < 30; i++) {
  const step = pick([0, 250, 2900, 3000, 9999]);
  const dip = pick([3, 20, 1000]);
  let at = 0;
  let h: any[] = [];
  const pushed = [];
  for (let k = next(60) + (i % 10 === 0 ? 300 : 0); k > 0; k--) {
    at += next(25) === 0 ? pick([-5000, -1, 61_000, 500]) : step;
    const metric = () => (next(dip) === 0 ? pick([null, 89]) : pick([90, 93, 100]));
    const s = { at, cpuPct: metric(), memPct: i % 3 === 0 ? metric() : 40 };
    pushed.push(s);
    h = fr.pushSample(h, s);
  }
  runs.push(rec(pushed, { kept: h.length, first: h[0]?.at ?? null, admission: fr.laneAdmission(h) }));
}

const snap = (total: number, free: number) => ({ cpuModel: "t", cores: 8, speedMHz: 1, cpuBusyPct: 20, memTotalMB: total, memFreeMB: free });
const mems = [[0, 0], [1, 0], [1000, 105], [1000, 104], [200, 1], [16_000, 4_000], [3, 2], [3, 1], [65_536, 1], [8192, 8192]];

emit("fleet_resources", {
  runs,
  mem_pct_of: mems.map(([total, free]) => rec({ total, free }, fr.memPctOf(snap(total!, free!)))),
});
