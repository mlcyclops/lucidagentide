// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_parity_capture.mjs
//
// P-PARITY-CAPTURE: the parity capture harness works end to end on both backends. Boots an isolated QA engine and a
// managed headless Chromium, captures one manifest entry frame-stepped (electron backend), then captures the zenity
// stand-in entry through the accessibility tree under a private Xvfb (native backend), and asserts for each: the clip
// and the annotated still exist, the clip is H.264 at 30 fps under 10 MB, its frame count equals the count the index
// recorded, and neither the clip nor the still is blank. Linux only (the native backend needs Xvfb, xdotool, AT-SPI).
//
// Run: node desktop/scripts/demo_p_parity_capture.mjs        (LUCID_PARITY_DEMO_PORT overrides engine port 7881)

import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isBlank, probeClip } from "./parity_capture/post.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CLI = join(HERE, "parity_capture", "cli.mjs");
const out = mkdtempSync(join(tmpdir(), "lucid-parity-demo-"));
const evid = join(out, "parity", "evidence");
const assert = (ok, msg) => { if (!ok) throw new Error(msg); };

function capture(args) {
  const r = spawnSync(process.execPath, [CLI, "capture", "--out", out, ...args], { stdio: "inherit" });
  assert(r.status === 0, `capture ${args.join(" ")} exited ${r.status}`);
}

async function check(id, side, frameStepped) {
  const mp4 = join(evid, `${id}-${side}.mp4`);
  const png = join(evid, `${id}-${side}.png`);
  assert(existsSync(mp4) && existsSync(png), `${id}-${side}: clip or still missing`);
  const index = JSON.parse(readFileSync(join(evid, `index-${side}.json`), "utf8"));
  const row = index.entries[id];
  assert(row, `${id}: not in index-${side}.json`);
  assert(index.frame_stepped === frameStepped, `${id}: frame_stepped is ${index.frame_stepped}`);
  const p = await probeClip(mp4);
  assert(p.codec === "h264" && p.pix_fmt === "yuv420p", `${id}: ${p.codec} ${p.pix_fmt}`);
  assert(Math.abs(p.fps - 30) < 0.01, `${id}: ${p.fps} fps`);
  assert(p.frames === row.frames && p.frames >= 30, `${id}: clip has ${p.frames} frames, index says ${row.frames}`);
  assert(p.bytes < 10_000_000, `${id}: ${p.bytes} bytes`);
  assert(!(await isBlank(mp4)) && !(await isBlank(png)), `${id}: blank clip or still`);
  console.log(`${id}-${side}: ${p.frames} frames, ${p.fps} fps, ${p.bytes} bytes, frame_stepped ${frameStepped}`);
}

try {
  capture(["--side", "before", "--backend", "electron", "--only", "SEARCH-PALETTE", "--port", process.env.LUCID_PARITY_DEMO_PORT ?? "7881"]);
  await check("SEARCH-PALETTE", "before", true);
  capture(["--side", "after", "--backend", "native", "--no-engine", "--manifest", join(HERE, "parity_capture", "fixtures", "standin.manifest.json"),
    "--cmd", "zenity --entry --title \"Parity stand-in\" --text \"Name\""]);
  await check("STANDIN-ENTRY", "after", false);
  console.log("P-PARITY-CAPTURE passed: one entry captured on each backend, frame counts match, nothing blank.");
} finally {
  rmSync(out, { recursive: true, force: true });
}
