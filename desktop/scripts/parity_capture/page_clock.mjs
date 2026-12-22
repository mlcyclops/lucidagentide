// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The stills path's page clock: installs the vendored virtual clock (vclock.js) and demo overlay (overlay.js) as page
// init scripts, so timers, requestAnimationFrame and CSS animations move only when the harness steps the clock and a
// still sits at the same virtual instant on every run and machine. No recording and no review: those stay in the
// external frame-stepped-capture scripts the --video path loads (see external_video.mjs). This runs from a fresh clone
// with nothing under ~/.agents.
//
// `tab` is the electron backend's shim: initScripts(), addInitScript(source), removeInitScript(id), reload(), run(fn).
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const SCRIPTS = ["vclock.js", "overlay.js"]; // order matters: the overlay animates on the clock the first installs
const MARK = "// PARITY-PAGE-CLOCK"; // a stable first line, independent of the file's own header, to find and replace our copies

const sourceOf = (name) => `${MARK} ${name}\n${readFileSync(join(HERE, name), "utf8")}`;

/** True for an init script this module installed: used to strip the clock and overlay when switching to a live take. */
export function isPageClockScript(source) {
  return source.startsWith(MARK);
}

/** Installs (or refreshes) the clock and overlay on the tab, sets the viewport, and reloads so they take effect. */
export async function installPageClock(tab, { width = 1440, height = 900 } = {}) {
  const have = await tab.initScripts();
  for (const name of SCRIPTS) {
    const src = sourceOf(name);
    const head = `${MARK} ${name}`;
    let current = false;
    for (const s of have) {
      if (s.source === src) current = true;
      else if (s.source.startsWith(head)) await tab.removeInitScript(s.id); // an older copy of this same script
    }
    if (!current) await tab.addInitScript(src);
  }
  await tab.run(async ({ page }, vp) => page.setViewport(vp), { args: [{ width, height, deviceScaleFactor: 1 }] });
  await tab.reload();
}
