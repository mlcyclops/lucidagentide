// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

export const SCHEMA = "lucid-parity-bench/1";
export const HOST_FIELDS = ["hostname", "cpuModel", "cores", "ramBytes", "gpu", "gpuDriver", "kernel", "os", "displayServer", "compositor", "resolution", "refreshHz", "powerProfile"];
export const IDLE_METRICS = ["idle.rss_kb", "idle.pss_kb", "idle.cpu_pct", "idle.threads", "idle.processes", "idle.voluntary_ctx_switches_per_s"];
const UNITS = new Set(["ms", "kB", "percent", "count", "per_s", "bytes"]);

const STARTUP = ["window_shown_ms", "first_paint_ms", "interactive_ms", "engine_ready_ms"];
export const FRAME_METRICS = ["frame_median_ms", "frame_p95_ms", "frame_p99_ms", "dropped_frames", "frames"];

/** Skip entries for the frame metrics under prefix when the driver has no frame timing; [] when it has. */
export function frameSkips(prefix, caps) {
  if (caps.frames) return [];
  return FRAME_METRICS.map((m) => ({ id: prefix + m, reason: "the driver reports no frame timing (capabilities.frames is false)" }));
}

export function REQUIRED_METRICS(driverName, viewIds = []) {
  const startup = (kinds) => ["cold", "warm"].flatMap((t) => kinds.map((k) => "startup." + t + "." + k));
  if (driverName !== "electron") return [...startup(["window_shown_ms", "engine_ready_ms"]), ...IDLE_METRICS];
  const views = viewIds.flatMap((v) =>
    ["open_ms", ...FRAME_METRICS, "pss_open_delta_kb", "pss_close_delta_kb", "cpu_pct", "gpu_cpu_pct"].map((m) => "view." + v + "." + m),
  );
  return [
    ...startup(STARTUP),
    ...IDLE_METRICS,
    ...views,
    "input.key_to_paint_ms",
    "scroll.frame_median_ms",
    "scroll.frame_p95_ms",
    "scroll.frame_p99_ms",
    "scroll.dropped_frames",
    "scroll.frames",
  ];
}

const fin = (x) => typeof x === "number" && Number.isFinite(x);

/** Returns a list of problems; empty means valid. */
export function validateResult(obj, requiredDriver) {
  const p = [];
  if (!obj || typeof obj !== "object") return ["result is not an object"];
  if (obj.schema !== SCHEMA) p.push("schema is " + JSON.stringify(obj.schema) + ", want " + SCHEMA);
  for (const k of ["label", "driver"]) if (!obj[k] || typeof obj[k] !== "string") p.push(k + " missing");
  const app = obj.app ?? {};
  if (!Array.isArray(app.cmd) || !app.cmd.length) p.push("app.cmd missing");
  const host = obj.host ?? {};
  for (const k of HOST_FIELDS) if (host[k] === undefined || host[k] === null || host[k] === "") p.push("host." + k + " empty");
  const run = obj.run ?? {};
  const skipped = Array.isArray(obj.skipped) ? obj.skipped : [];
  const skipIds = skipped.map((s) => s && s.id);
  for (const s of skipped) if (!s || !s.id || !s.reason) p.push("skipped entry needs id and reason: " + JSON.stringify(s));
  const alias = { views: "view" }; // a skipped phase name covers its metric ids
  const isSkipped = (id) => skipIds.some((s) => s === id || id.startsWith((alias[s] ?? s) + "."));
  if (!Number.isInteger(run.runs) || run.runs < 1) p.push("run.runs invalid");
  const w = run.window;
  if (!(w && w.verified === true && fin(w.width) && fin(w.height)) && !isSkipped("run.window")) p.push("run.window not verified");
  const metrics = obj.metrics ?? {};
  for (const [id, m] of Object.entries(metrics)) {
    if (!m || typeof m !== "object") { p.push(id + ": not an object"); continue; }
    if (!UNITS.has(m.unit)) p.push(id + ": bad unit " + m.unit);
    const s = m.samples;
    if (!Array.isArray(s) || s.length === 0) { p.push(id + ": empty sample list"); continue; }
    if (!s.every(fin)) { p.push(id + ": non-finite sample"); continue; }
    if (m.n !== s.length) p.push(id + ": n " + m.n + " != samples.length " + s.length);
    if (![m.min, m.median, m.p95, m.max].every(fin)) { p.push(id + ": summary not finite"); continue; }
    if (!(m.min <= m.median && m.median <= m.p95 && m.p95 <= m.max)) p.push(id + ": min <= median <= p95 <= max violated");
    if (Number.isInteger(run.runs) && s.length < run.runs) p.push(id + ": " + s.length + " samples, run.runs is " + run.runs);
    if (Array.isArray(m.warmupSamples) && !m.warmupSamples.every(fin)) p.push(id + ": non-finite warmup sample");
  }
  const driver = requiredDriver ?? obj.driver;
  const viewIds = (obj.views ?? []).map((v) => v.id);
  for (const id of REQUIRED_METRICS(driver, viewIds)) if (!(id in metrics) && !isSkipped(id)) p.push("missing required metric " + id);
  return p;
}
