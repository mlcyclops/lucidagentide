// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_parity_capture.mjs
//
// P-PARITY-CAPTURE: the parity capture harness works end to end on both backends, in stills mode (its default; by
// owner order of 2026-12-21 this project's evidence is annotated screenshots, so no video is recorded or encoded here).
//   1. Interrupted run: a capture is sent SIGTERM once its QA engine serves; it must exit 143 and leave neither the
//      engine port nor Chromium's debugging port held.
//   2. Electron backend, same --out and port (so the relaunch after an interrupted run is part of the check): two
//      entries walked in managed headless Chromium, the command palette and one whose target sits below the fold of
//      the Settings body, which must be scrolled into view before the pointer goes to it; the same entry drags inside
//      the search box, clicks at a point of the card, leaves a key held for the harness to release, and takes an extra
//      still (SCROLL-REVEAL-before-settings-open.png) earlier in the walk.
//   3. Native backend: the zenity stand-in entry through the accessibility tree under a private Xvfb (with a hover at
//      a point of a button and a key held and released through xdotool).
// For each entry: every annotated still the index lists exists, is 1440x944 (the 1440x900 window plus the 44 px
// caption strip) and is not blank; the index says mode stills and has no frame data; no .mp4 and no frame directory
// exists anywhere under the output. After the last run nothing may listen on the engine port. Linux only (the native
// backend needs Xvfb, xdotool, AT-SPI, ImageMagick).
//
// Run: node desktop/scripts/demo_p_parity_capture.mjs        (LUCID_PARITY_DEMO_PORT overrides engine port 7881;
//      LUCID_PARITY_DEMO_KEEP=1 leaves the output directory for a look at the stills; TMPDIR moves it off /tmp)

import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { portHolder } from "./parity_capture/lifecycle.mjs";
import { isBlank } from "./parity_capture/post.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const CLI = join(HERE, "parity_capture", "cli.mjs");
const FIXTURES = join(HERE, "parity_capture", "fixtures");
const PORT = Number(process.env.LUCID_PARITY_DEMO_PORT ?? 7881);
const out = mkdtempSync(join(tmpdir(), "lucid-parity-demo-"));
const evid = join(out, "parity", "evidence");
const assert = (ok, msg) => { if (!ok) throw new Error(msg); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ELECTRON = ["--side", "before", "--backend", "electron", "--manifest", join(FIXTURES, "electron.manifest.json"), "--port", String(PORT)];

/** Runs a capture to its end; stderr is shown and returned. */
function capture(args) {
  const r = spawnSync(process.execPath, [CLI, "capture", "--out", out, ...args], { stdio: ["inherit", "inherit", "pipe"], encoding: "utf8" });
  process.stderr.write(r.stderr);
  assert(r.status === 0, `capture ${args.join(" ")} exited ${r.status}`);
  return r.stderr;
}

async function portsFree(what) {
  for (const p of [PORT, PORT + 1500]) {
    const h = await portHolder(p);
    assert(!h, `${what}: port ${p} is still held${h?.pid ? ` by PID ${h.pid}` : ""}`);
  }
}

async function interrupted() {
  const child = spawn(process.execPath, [CLI, "capture", "--out", out, ...ELECTRON, "--only", "SEARCH-PALETTE"], { stdio: "inherit" });
  const exit = once(child, "exit");
  let serving = false;
  for (let i = 0; i < 480 && !serving && child.exitCode === null; i++) {
    serving = await fetch(`http://127.0.0.1:${PORT}/`).then((r) => r.ok, () => false);
    if (!serving) await sleep(500);
  }
  assert(serving, "interrupted run: the QA engine never served");
  await sleep(3000); // into the Chromium launch, so both the engine and the browser are up when the signal lands
  child.kill("SIGTERM");
  const [code] = await exit;
  assert(code === 143, `interrupted run: exited ${code}, wanted 143`);
  await portsFree("after SIGTERM");
  console.log(`interrupted run: exit 143, ports ${PORT} and ${PORT + 1500} free`);
}

/** Width and height from a PNG's IHDR chunk. */
function pngSize(file) {
  const b = readFileSync(file);
  assert(b.subarray(1, 4).toString() === "PNG", `${file}: not a PNG`);
  return `${b.readUInt32BE(16)}x${b.readUInt32BE(20)}`;
}

async function check(id, side, names) {
  const index = JSON.parse(readFileSync(join(evid, `index-${side}.json`), "utf8"));
  const row = index.entries[id];
  assert(row, `${id}: not in index-${side}.json`);
  assert(index.mode === "stills" && row.mode === "stills", `${id}: index mode is ${index.mode}, record mode is ${row.mode}`);
  assert(!("frame_stepped" in index) && !("frames" in row) && !("mp4" in row), `${id}: a stills index carries frame data`);
  assert(/^[0-9a-f]{40}$/.test(row.commit), `${id}: record has no commit`);
  const want = names.map((n) => `${id}-${side}${n ? `-${n}` : ""}.png`);
  assert(JSON.stringify(row.stills) === JSON.stringify(want), `${id}: index lists ${JSON.stringify(row.stills)}, wanted ${JSON.stringify(want)}`);
  for (const f of want) {
    const size = pngSize(join(evid, f)); // throws when the still is missing
    assert(size === "1440x944", `${f}: ${size}, wanted 1440x944`);
    assert(!(await isBlank(join(evid, f))), `${f}: blank`);
  }
  console.log(`${id}-${side}: ${want.length} still(s), 1440x944, not blank`);
}

function noVideo() {
  const hits = readdirSync(out, { recursive: true }).filter((f) => /\.mp4$|\.frames$/.test(f));
  assert(!hits.length, `stills mode wrote video output: ${hits.join(", ")}`);
}

try {
  await portsFree("before the demo"); // a clear message here beats a confusing one later
  await interrupted();
  const log = capture(ELECTRON);
  await check("SEARCH-PALETTE", "before", [""]);
  await check("SCROLL-REVEAL", "before", ["", "settings-open"]);
  const scrolls = [...log.matchAll(/^scroll (\S+) by (-?\d+) px$/gm)].map((m) => [m[1], Number(m[2])]);
  assert(scrolls.some(([css, dy]) => css === "#setBody" && dy > 0), `SCROLL-REVEAL: no scroll of #setBody toward the card (saw ${JSON.stringify(scrolls)})`);
  assert(scrolls.some(([css, dy]) => css === "#setBody" && dy === -400), `SCROLL-REVEAL: the scroll step by -400 px did not run on #setBody (saw ${JSON.stringify(scrolls)})`);
  assert(/^click at \d+,\d+$/m.test(log), "SCROLL-REVEAL: the click at a point of the card did not run");
  assert(/^drag \d+,\d+ to \d+,\d+ in 15 steps$/m.test(log), "SCROLL-REVEAL: the 0.5 s drag was not stepped over 15 clock steps");
  assert(/^released held key Shift/m.test(log), "SCROLL-REVEAL: the key left held was not released at the end of the entry");
  await portsFree("after the electron run");
  capture(["--side", "after", "--backend", "native", "--no-engine", "--manifest", join(FIXTURES, "standin.manifest.json"),
    "--cmd", "zenity --entry --title \"Parity stand-in\" --text \"Name\""]);
  await check("STANDIN-ENTRY", "after", [""]);
  noVideo();
  console.log("P-PARITY-CAPTURE passed (stills mode): an interrupted run cleaned up, two entries walked on electron (one scrolled into view, with an extra still), one on native, every still 1440x944 and not blank, no video written.");
} finally {
  if (process.env.LUCID_PARITY_DEMO_KEEP) console.log(`LUCID_PARITY_DEMO_KEEP: output left in ${out}`);
  else rmSync(out, { recursive: true, force: true });
}
