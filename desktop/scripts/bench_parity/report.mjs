// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Markdown tables from a parity bench result JSON: bun desktop/scripts/bench_parity/report.mjs <result.json>

import { readFileSync } from "node:fs";

const fmt = (x) => (typeof x === "number" ? String(Math.round(x * 100) / 100) : "");
const clean = (s) => String(s).replace(/[\u2013\u2014]/g, "-");

function table(head, rows) {
  return ["| " + head.join(" | ") + " |", "| " + head.map(() => "---").join(" | ") + " |", ...rows.map((r) => "| " + r.join(" | ") + " |")].join("\n");
}

const PHASES = [
  ["startup", "Startup"],
  ["idle", "Idle"],
  ["view", "Views"],
  ["input", "Input"],
  ["scroll", "Scroll"],
];

const NOTES = [
  "Views phase: the views of one launch are opened one after another. A view's memory deltas are taken against the memory just before it opened, so pss_close_delta_kb of a view includes whatever earlier views of the same launch left behind and depends on the catalog order.",
  "The window is floated and resized right after the compositor maps it, while the app is still painting. That is the same for every app measured, but first_paint and interactive include the effect.",
  "Idle numbers are taken with the automation client detached; the app's debugging port, if any, stays open.",
];

export function render(r) {
  const out = [];
  out.push("# Parity bench: " + r.label + " (driver " + r.driver + ")", "");
  out.push("Run " + r.run.startedAt + " to " + r.run.finishedAt + ", " + r.run.runs + " runs, " + r.run.warmups + " warmups" + (r.run.belowBaselineMinimum ? " (below the baseline minimum of 10 and 2)" : "") + ".", "");
  for (const [prefix, title] of PHASES) {
    const ids = Object.keys(r.metrics).filter((id) => id.split(".")[0] === prefix);
    if (!ids.length) continue;
    out.push("## " + title, "");
    out.push(table(["metric", "unit", "n", "min", "median", "p95", "max", "p99"], ids.map((id) => {
      const m = r.metrics[id];
      return [id, m.unit, m.n, fmt(m.min), fmt(m.median), fmt(m.p95), fmt(m.max), fmt(m.p99)];
    })), "");
  }
  out.push("## Run", "");
  const rn = r.run;
  out.push(table(["field", "value"], [
    ["offline", String(rn.offline)],
    ["refreshHz", String(rn.refreshHz ?? "unknown")],
    ["droppedFrameThresholdMs", String(rn.droppedFrameThresholdMs ?? "unknown")],
    ...Object.entries(rn.definitions ?? {}).map(([k, v]) => ["definition " + k, v]),
  ]), "");
  if (r.app.coldEviction?.length) out.push("## Cold start eviction", "", table(["run", "warmup", "cached before", "cached after"], r.app.coldEviction.map((e) => [String(e.run), String(e.warmup), fmt(e.cachedFractionBefore), fmt(e.cachedFraction)])), "");
  out.push("## Host", "");
  out.push(table(["field", "value"], Object.entries(r.host).map(([k, v]) => [k, String(v)])), "");
  out.push("## App", "");
  const w = r.run.window;
  out.push(table(["field", "value"], [
    ["cmd", "`" + r.app.cmd.join(" ") + "`"],
    ["installDir", r.app.installDir ?? ""],
    ["installedBytes", String(r.app.installedBytes ?? "")],
    ...(r.app.packages ?? []).map((p) => ["package " + p.file, String(p.bytes)]),
    ...Object.entries(r.app.meta ?? {}).map(([k, v]) => ["meta." + k, String(v)]),
    ["window", w ? w.width + "x" + w.height + (w.verified ? " verified" : " unverified") + (w.xwayland ? ", XWayland" : ", native Wayland") : "none"],
  ]), "");
  if (r.views?.length) out.push("## Views", "", table(["id", "label", "evidence"], r.views.map((v) => [v.id, v.label, v.evidence])), "");
  out.push("## Notes", "", NOTES.map((n) => "- " + n).join("\n"), "");
  out.push("## Skipped", "");
  out.push(r.skipped?.length ? r.skipped.map((s) => "- " + s.id + ": " + s.reason).join("\n") : "Nothing skipped.", "");
  return clean(out.join("\n"));
}

if (import.meta.main) {
  const f = process.argv[2];
  if (!f) {
    console.error("usage: report.mjs <result.json>");
    process.exit(2);
  }
  console.log(render(JSON.parse(readFileSync(f, "utf8"))));
}
