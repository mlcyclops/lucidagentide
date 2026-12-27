// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Acceptance tests for bench_parity/schema.mjs, written from the spec (criterion 2).
import { expect, test } from "bun:test";
// @ts-ignore untyped .mjs
import { REQUIRED_METRICS, validateResult } from "./schema.mjs";

const VIEWS = ["agent_worlds", "fleet_orbit"];

function metric(n: number) {
  const samples = Array.from({ length: n }, (_, i) => i + 1);
  return { unit: "ms", needsDriver: false, samples, warmupSamples: [], n, min: 1, median: Math.ceil(n / 2), p95: n, max: n };
}

function valid(driver = "electron", views = VIEWS) {
  const metrics: Record<string, unknown> = {};
  for (const id of REQUIRED_METRICS(driver, views)) metrics[id] = metric(1);
  return {
    schema: "lucid-parity-bench/1",
    label: driver,
    driver,
    app: { cmd: ["x"], installDir: "/x", installedBytes: 1, packages: [], meta: {} },
    host: {
      hostname: "h", cpuModel: "c", cores: 1, ramBytes: 1, gpu: "g", gpuDriver: "d", kernel: "k", os: "o",
      displayServer: "wayland", compositor: "hyprland", resolution: "1920x1080", refreshHz: 60, powerProfile: "balanced",
    },
    run: {
      startedAt: "2026-01-01T00:00:00Z", finishedAt: "2026-01-01T00:01:00Z", runs: 1, warmups: 0, idleSeconds: 5,
      frameSeconds: 2, window: { width: 1440, height: 900, verified: true, xwayland: false },
      loadAvgStart: [0, 0, 0], loadAvgEnd: [0, 0, 0], belowBaselineMinimum: true, argv: [],
    },
    views: views.map((id) => ({ id, label: id, evidence: "src/x.ts:1" })),
    metrics,
    raw: { frames: {}, keyToPaint: [] },
    skipped: [] as { id: string; reason: string }[],
  };
}

const clone = <T,>(o: T): T => JSON.parse(JSON.stringify(o));

test("REQUIRED_METRICS electron lists the exact ids", () => {
  const ids: string[] = REQUIRED_METRICS("electron", VIEWS);
  for (const w of ["cold", "warm"])
    for (const m of ["window_shown_ms", "first_paint_ms", "interactive_ms", "engine_ready_ms"])
      expect(ids).toContain(`startup.${w}.${m}`);
  for (const m of ["rss_kb", "pss_kb", "cpu_pct", "threads", "processes", "voluntary_ctx_switches_per_s"])
    expect(ids).toContain(`idle.${m}`);
  for (const v of VIEWS)
    for (const m of ["open_ms", "frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames", "pss_open_delta_kb", "pss_close_delta_kb", "cpu_pct", "gpu_cpu_pct"])
      expect(ids).toContain(`view.${v}.${m}`);
  expect(ids).toContain("input.key_to_paint_ms");
  for (const m of ["frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames"]) expect(ids).toContain(`scroll.${m}`);
  expect(new Set(ids).size).toBe(ids.length);
});

test("REQUIRED_METRICS none is window_shown, engine_ready and idle only", () => {
  const ids: string[] = REQUIRED_METRICS("none", []);
  expect(ids).toContain("startup.cold.window_shown_ms");
  expect(ids).toContain("startup.warm.engine_ready_ms");
  expect(ids).toContain("idle.pss_kb");
  expect(ids.some((i) => i.includes("first_paint") || i.includes("interactive") || i.startsWith("view.") || i.startsWith("input.") || i.startsWith("scroll."))).toBe(false);
});

test("a complete result validates clean", () => {
  expect(validateResult(valid())).toEqual([]);
});

test("missing required metric is rejected", () => {
  const r = valid();
  delete (r.metrics as any)["idle.pss_kb"];
  expect(validateResult(r).length).toBeGreaterThan(0);
});

test("empty sample list is rejected", () => {
  const r: any = valid();
  r.metrics["idle.pss_kb"].samples = [];
  r.metrics["idle.pss_kb"].n = 0;
  expect(validateResult(r).length).toBeGreaterThan(0);
});

test("NaN is rejected", () => {
  const r: any = valid();
  r.metrics["idle.cpu_pct"].samples = [NaN];
  r.metrics["idle.cpu_pct"].median = NaN;
  expect(validateResult(r).length).toBeGreaterThan(0);
});

test("n different from samples.length is rejected", () => {
  const r: any = valid();
  r.metrics["idle.rss_kb"].n = 3;
  expect(validateResult(r).length).toBeGreaterThan(0);
});

test("wrong schema string is rejected", () => {
  const r: any = valid();
  r.schema = "lucid-parity-bench/2";
  expect(validateResult(r).length).toBeGreaterThan(0);
});

test("fewer samples than run.runs is rejected", () => {
  const r: any = valid();
  r.run.runs = 3;
  expect(validateResult(r).length).toBeGreaterThan(0);
});

test("a metric listed in skipped instead of metrics is accepted", () => {
  const r: any = clone(valid());
  delete r.metrics["idle.threads"];
  r.skipped.push({ id: "idle.threads", reason: "not measurable" });
  expect(validateResult(r)).toEqual([]);
});

test("driver none needs only the driver-free metrics", () => {
  const r: any = valid("none", []);
  expect(validateResult(r)).toEqual([]);
});

test("non-object input yields problems, not a throw", () => {
  expect(validateResult(null as any).length).toBeGreaterThan(0);
});
