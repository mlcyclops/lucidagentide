// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_777.mjs
//
// Issue #777: the model picker header read "MODELclaude-opus-5-5". The header holds "Model", the current
// value (.cur) and the "updating…" spinner; while models are pending the spinner takes margin-left:auto and
// .cur sat flush against the label. This opens the real picker with a real click and asserts, in every theme
// and window size given, that:
//   1. the gap between the "Model" text and .cur is >= 6px (with the spinner visible on a fresh HOME);
//   2. document.elementFromPoint at the .cur center hits .cur (nothing covers it);
//   3. .cur stays on one line;
//   4. auditBoxes (demo_p_spacing_1.mjs) finds no touching boxes in the popover's model header.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8008/ node desktop/scripts/demo_777.mjs
// (launches a headless Chrome; CHROME_PATH overrides the binary; LUCID_DEMO_SHOTS=dir saves frames).

import { auditBoxes } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [960, 640], [940, 600]];
export const THEMES = ["lucid-dark", "lucid-light", "contrast"];

export async function verify777(page, { theme, shot } = {}) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  if (theme) await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
  await page.keyboard.press("Escape").catch(() => {});
  const badge = await page.waitForSelector("#modelBadge", { visible: true, timeout: 15000 });
  await badge.click();
  await page.waitForSelector(".popover.show .cfg-lbl .cur", { visible: true, timeout: 5000 });
  await new Promise((r) => setTimeout(r, 300));
  const m = await page.evaluate(() => {
    const cur = document.querySelector(".popover.show .cfg-lbl .cur");
    const lbl = cur.parentElement;
    const range = document.createRange();
    range.selectNodeContents(lbl.firstChild); // the "Model" text node
    const t = range.getBoundingClientRect();
    const c = cur.getBoundingClientRect();
    const hit = document.elementFromPoint(c.left + c.width / 2, c.top + c.height / 2);
    const spin = lbl.querySelector(".cfg-loading");
    return {
      gap: c.left - t.right,
      hits: hit === cur || cur.contains(hit),
      oneLine: cur.getClientRects().length === 1,
      spinner: !!spin && !spin.hidden && spin.getBoundingClientRect().width > 0,
      text: lbl.textContent.trim(),
    };
  });
  if (shot) await page.screenshot({ path: shot });
  const boxes = await page.evaluate(auditBoxes, ".popover.show .cfg-sec:first-child .cfg-lbl", 4);
  await page.keyboard.press("Escape");
  assert(m.gap >= 6, `label/value gap ${m.gap.toFixed(1)}px < 6px ("${m.text}")`);
  assert(m.hits, "elementFromPoint at .cur center does not hit .cur");
  assert(m.oneLine, ".cur wraps");
  assert(boxes.length === 0, `auditBoxes: ${JSON.stringify(boxes)}`);
  return m;
}

if (process.argv[1]?.endsWith("demo_777.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const shots = process.env.LUCID_DEMO_SHOTS;
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_PATH ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    headless: true,
  });
  let failed = 0;
  try {
    const page = await browser.newPage();
    for (const [w, h] of SIZES) {
      await page.setViewport({ width: w, height: h });
      await page.goto(url, { waitUntil: "domcontentloaded" });
      // Fresh HOME: dismiss the first-run gates with their own Skip buttons until nothing covers the badge.
      for (let i = 0; i < 40; i++) {
        await page.evaluate(() => {
          for (const s of ["#roleGateSkip", "#emailGateSkip", "#govGate [data-gov=no]", "#provChoice [data-prov=later]"]) { const b = document.querySelector(s); if (b?.offsetWidth) b.click(); }
        });
        const free = await page.evaluate(() => {
          const b = document.getElementById("modelBadge");
          if (!b?.offsetWidth) return false;
          const r = b.getBoundingClientRect();
          return b.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
        });
        if (free && i > 8) break;
        await new Promise((r) => setTimeout(r, 500));
      }
      for (const theme of THEMES) {
        const tag = `${theme}-${w}x${h}`;
        try {
          const m = await verify777(page, { theme, shot: shots ? `${shots}/${tag}.png` : undefined });
          console.log(`PASS ${tag} gap=${m.gap.toFixed(1)} spinner=${m.spinner}`);
        } catch (e) { failed++; console.log(`FAIL ${tag}: ${e.message}`); }
      }
    }
  } finally { await browser.close(); }
  if (failed) { console.log(`#777 demo: ${failed} failure(s)`); process.exit(1); }
  console.log("#777 demo passed: model picker label and value are visibly separated in every theme and size.");
}
