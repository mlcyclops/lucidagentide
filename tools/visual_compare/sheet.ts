// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// One sheet per screen, theme and size: the old screenshot left, the new one right, same scale, labelled. Composed by
// the private headless browser, so no image tool is needed.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import type { Shot } from "./types.ts";

const escape = (s: string) => s.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]!);

export interface Panel {
  label: string;
  png: string;
  /** Shown instead of a picture when there is none. */
  missing: string;
}

export async function sheets(repo: string, chromium: string, jobs: { file: string; shot: Shot; panels: [Panel, Panel] }[]) {
  const puppeteer = createRequire(join(repo, "package.json"))("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath: chromium, headless: "shell", args: ["--force-color-profile=srgb", "--hide-scrollbars", "--disable-gpu"] });
  try {
    const page = await browser.newPage();
    for (const { file, shot, panels } of jobs) {
      const cell = (p: Panel) =>
        `<figure><figcaption>${escape(p.label)}</figcaption>${existsSync(p.png) ? `<img src="data:image/png;base64,${readFileSync(p.png).toString("base64")}">` : `<div>${escape(p.missing)}</div>`}</figure>`;
      await page.setViewport({ width: shot.width * 2 + 8, height: shot.height + 28, deviceScaleFactor: 1 });
      await page.setContent(`<style>body{margin:0;display:flex;gap:8px;background:#f0a020;font:14px/28px Inter,sans-serif}
figure{margin:0;width:${shot.width}px;background:#fff}figcaption{height:28px;padding:0 10px;background:#111;color:#fff;white-space:nowrap}
img,div{display:block;width:${shot.width}px;height:${shot.height}px}div{color:#111;text-align:center;line-height:${shot.height}px}</style>${panels.map(cell).join("")}`);
      writeFileSync(file, await page.screenshot({ type: "webp", quality: 80 }));
    }
  } finally {
    await browser.close();
  }
}
