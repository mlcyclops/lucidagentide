// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.1 (ADR-0741): the update card's bar and time estimate. What must hold, as the person updating sees it:
//   - the bar fills by work done, each phase weighted by its work units (Download, Verify, Ready);
//   - the bar never moves backward: not when the download rate collapses, not when a phase restarts from zero,
//     not when the download total grows, not when an earlier phase reports again;
//   - no time estimate until 5 s have passed AND 3 one-second rate samples exist; then remaining / smoothed rate;
//   - while the CPU is busy the estimate uses the slower of the recent and smoothed rates, so it does not slip;
//   - the estimate reads "under a minute" or "about N min", never a raw number of seconds.

import { describe, expect, test } from "bun:test";
import { cpuBusy, etaText, UpdateProgress, type ProgressView } from "./update_progress.ts";

const W = { download: 900, verify: 100, ready: 0 };

describe("weights", () => {
  test("phases weigh by work units", () => {
    const p = new UpdateProgress(W, 0);
    expect(p.report("download", 450, 900, 100).fraction).toBeCloseTo(0.45, 5);
    expect(p.report("download", 900, 900, 200).fraction).toBeCloseTo(0.9, 5);
    expect(p.report("verify", 50, 100, 300).fraction).toBeCloseTo(0.95, 5);
  });

  test("the download total from electron-updater replaces the download weight", () => {
    const p = new UpdateProgress({ download: 1, verify: 100, ready: 0 }, 0);
    // a 300-unit differential download plus 100 units of verify: half the download is 150 / 400
    expect(p.report("download", 150, 300, 100).fraction).toBeCloseTo(150 / 400, 5);
  });

  test("ready is full", () => {
    const p = new UpdateProgress(W, 0);
    p.report("download", 10, 900, 100);
    const v = p.report("ready", 0, 0, 200);
    expect(v.phase).toBe("ready");
    expect(v.fraction).toBe(1);
  });

  test("fraction stays inside 0..1", () => {
    const p = new UpdateProgress(W, 0);
    expect(p.report("download", 0, 900, 0).fraction).toBe(0);
    expect(p.report("download", 5000, 900, 10).fraction).toBeLessThanOrEqual(1);
  });
});

describe("the bar never decreases", () => {
  const monotonic = (views: ProgressView[]) => {
    for (let i = 1; i < views.length; i++) expect(views[i].fraction).toBeGreaterThanOrEqual(views[i - 1].fraction);
  };

  test("under a rate collapse", () => {
    const p = new UpdateProgress(W, 0);
    const views: ProgressView[] = [];
    let done = 0;
    for (let t = 1; t <= 10; t++) views.push(p.report("download", (done += 60), 900, t * 1000)); // fast
    for (let t = 11; t <= 40; t++) views.push(p.report("download", (done += 1), 900, t * 1000)); // collapses to 1 unit/s
    monotonic(views);
    expect(views.at(-1)!.fraction).toBeCloseTo(630 / 1000, 5);
  });

  test("under a phase restart (done goes back to zero)", () => {
    const p = new UpdateProgress(W, 0);
    const a = p.report("download", 900, 900, 1000);
    const b = p.report("verify", 80, 100, 2000);
    const c = p.report("verify", 0, 100, 3000); // verify starts over
    const d = p.report("verify", 40, 100, 4000);
    expect(b.fraction).toBeGreaterThan(a.fraction);
    expect(c.fraction).toBeGreaterThanOrEqual(b.fraction);
    expect(d.fraction).toBeGreaterThanOrEqual(c.fraction);
    // and it moves again once the restarted phase passes its old high-water mark
    expect(p.report("verify", 100, 100, 5000).fraction).toBeCloseTo(1, 5);
  });

  test("when the download restarts from zero", () => {
    const p = new UpdateProgress(W, 0);
    const a = p.report("download", 600, 900, 1000);
    const b = p.report("download", 0, 900, 2000);
    expect(b.fraction).toBeGreaterThanOrEqual(a.fraction);
  });

  test("when the download total grows", () => {
    const p = new UpdateProgress(W, 0);
    const a = p.report("download", 450, 900, 1000);
    const b = p.report("download", 460, 9000, 2000);
    expect(b.fraction).toBeGreaterThanOrEqual(a.fraction);
  });

  test("when an earlier phase reports after a later one", () => {
    const p = new UpdateProgress(W, 0);
    const a = p.report("verify", 50, 100, 1000);
    const b = p.report("download", 100, 900, 2000);
    expect(b.fraction).toBeGreaterThanOrEqual(a.fraction);
  });
});

describe("ETA gating", () => {
  test("hidden before 5 s even with many samples", () => {
    const p = new UpdateProgress(W, 0);
    let v!: ProgressView;
    for (let t = 1; t <= 4; t++) v = p.report("download", t * 10, 900, t * 1000);
    expect(v.etaMs).toBeNull();
    expect(v.eta).toBeNull();
  });

  test("hidden after 5 s with fewer than 3 one-second samples", () => {
    const p = new UpdateProgress(W, 0);
    p.report("download", 0, 900, 0); // baseline
    expect(p.report("download", 60, 900, 6000).etaMs).toBeNull(); // sample 1
    expect(p.report("download", 65, 900, 6500).etaMs).toBeNull(); // under 1 s since the last sample: not a sample
    expect(p.report("download", 70, 900, 7000).etaMs).toBeNull(); // sample 2
    const v = p.report("download", 80, 900, 8000); // sample 3
    expect(v.etaMs).not.toBeNull();
    expect(typeof v.eta).toBe("string");
  });

  test("reports inside one second are one sample, not three", () => {
    const p = new UpdateProgress(W, 0);
    p.report("download", 0, 900, 0);
    p.report("download", 10, 900, 5000); // sample 1
    p.report("download", 11, 900, 5100);
    p.report("download", 12, 900, 5200);
    expect(p.report("download", 13, 900, 5300).etaMs).toBeNull();
  });

  test("shown at 5 s with 3 samples, near remaining / rate on a steady rate", () => {
    const p = new UpdateProgress({ download: 10_000, verify: 0, ready: 0 }, 0);
    let v!: ProgressView;
    for (let t = 0; t <= 6; t++) v = p.report("download", t * 100, 10_000, t * 1000); // 100 units/s
    expect(v.etaMs).not.toBeNull();
    const expected = ((10_000 - 600) / 100) * 1000; // 94 s
    expect(v.etaMs!).toBeGreaterThan(expected * 0.8);
    expect(v.etaMs!).toBeLessThan(expected * 1.2);
    expect(v.eta).toBe(etaText(v.etaMs!));
  });

  test("a busy CPU widens the estimate to the slower rate", () => {
    const run = (busy: number) => {
      const p = new UpdateProgress({ download: 100_000, verify: 0, ready: 0 }, 0);
      let done = 0;
      let v!: ProgressView;
      for (let t = 0; t <= 10; t++) v = p.report("download", (done += 1000), 100_000, t * 1000, busy); // 1000 units/s
      for (let t = 11; t <= 13; t++) v = p.report("download", (done += 100), 100_000, t * 1000, busy); // slows to 100/s
      return v.etaMs!;
    };
    const idle = run(0);
    const busy = run(0.95);
    expect(idle).not.toBeNull();
    expect(busy).toBeGreaterThan(idle);
    // the slower (latest-sample) rate is 100 units/s, with 88,700 units left
    expect(busy).toBeGreaterThan(((100_000 - 11_300) / 100) * 1000 * 0.8);
  });
});

describe("rounding", () => {
  test.each([
    [0, "under a minute"],
    [1_000, "under a minute"],
    [30_000, "under a minute"],
    [59_000, "under a minute"],
    [170_000, "about 3 min"],
    [180_000, "about 3 min"],
    [190_000, "about 3 min"],
    [600_000, "about 10 min"],
  ])("%p ms reads %p", (ms, text) => {
    expect(etaText(ms)).toBe(text);
  });

  test("never a raw seconds count and never an em dash", () => {
    for (const ms of [0, 59_999, 61_000, 3_600_000]) {
      expect(etaText(ms)).not.toMatch(/\bs(ec)?\b|\u2014/);
    }
  });
});

describe("cpuBusy from os.cpus() deltas", () => {
  const cpu = (user: number, sys: number, idle: number) => ({ model: "x", speed: 1, times: { user, nice: 0, sys, idle, irq: 0 } });

  test("all idle reads 0, no idle reads 1", () => {
    expect(cpuBusy([cpu(0, 0, 0)], [cpu(0, 0, 1000)])).toBe(0);
    expect(cpuBusy([cpu(0, 0, 0)], [cpu(800, 200, 0)])).toBe(1);
  });

  test("averages across cpus", () => {
    expect(cpuBusy([cpu(0, 0, 0), cpu(0, 0, 0)], [cpu(1000, 0, 0), cpu(0, 0, 1000)])).toBeCloseTo(0.5, 5);
  });

  test("uses the delta, not the totals since boot", () => {
    expect(cpuBusy([cpu(10_000, 0, 0)], [cpu(10_000, 0, 1000)])).toBe(0);
  });

  test("no elapsed time reads 0", () => {
    expect(cpuBusy([cpu(5, 5, 5)], [cpu(5, 5, 5)])).toBe(0);
  });
});
