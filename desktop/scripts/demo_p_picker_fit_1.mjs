// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_picker_fit_1.mjs
//
// P-PICKER.FIT1: the model picker's Mode and Thinking sections are never cut off. The picker draws its model list
// after the popover opens, so the first fit measured an almost empty card; with `.popover{overflow:hidden}` later in
// the same rule, the cap clipped everything under the list. popover() now refits when its sections change size and
// measures layout size (not the animated transform), and a capped card scrolls. This opens the picker at a tall and
// a short window height and proves: tall, Mode and Thinking are inside the card with no scrollbar; short, the card
// scrolls and Thinking comes into view at the bottom.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_picker_fit_1.mjs
// against a QA instance whose models are connected, never a user's working session.

const endpoint = process.env.LUCID_DEMO_CDP_URL;
const url = process.env.LUCID_DEMO_URL;
if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const { default: puppeteer } = await import("puppeteer-core");
const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
const failures = [];
const check = (ok, what) => { console.log(`  ${ok ? "ok" : "x "} ${what}`); if (!ok) failures.push(what); };

const measure = (page) => page.evaluate(() => {
  const p = document.querySelector(".popover.show");
  if (!p) return null;
  const card = p.getBoundingClientRect();
  const sec = (name) => [...p.querySelectorAll(".cfg-lbl")].find((l) => l.textContent.trim().startsWith(name))?.closest(".cfg-sec") ?? null;
  const inside = (el) => { if (!el) return false; const r = el.getBoundingClientRect(); return r.top >= card.top - 1 && r.bottom <= card.bottom + 1; };
  return { scrolls: p.scrollHeight > p.clientHeight + 1, mode: inside(sec("Mode")), thinking: inside(sec("Thinking")), hasMode: !!sec("Mode"), hasThinking: !!sec("Thinking") };
});

try {
  const page = (await browser.pages()).find((p) => p.url().startsWith(url));
  if (!page) throw new Error(`No existing QA page at ${url}`);
  for (const height of [1000, 560]) {
    await page.setViewport({ width: 1600, height });
    await page.keyboard.press("Escape");
    await pause(300);
    await page.click("button.model-badge");
    await pause(2500); // the list draws, the live list may swap in, the card refits
    const m = await measure(page);
    check(!!m && m.hasMode && m.hasThinking, `${height}px: the picker has Mode and Thinking sections`);
    if (!m) continue;
    if (height === 1000) {
      check(m.mode && m.thinking, `${height}px: Mode and Thinking sit inside the card`);
      check(!m.scrolls, `${height}px: the card fits without a scrollbar`);
    } else {
      check(m.scrolls, `${height}px: the capped card scrolls instead of clipping`);
      await page.evaluate(() => { const p = document.querySelector(".popover.show"); p.scrollTop = p.scrollHeight; });
      await pause(300);
      const end = await measure(page);
      check(!!end?.thinking, `${height}px: scrolled to the end, Thinking is in view`);
    }
  }
  await page.keyboard.press("Escape");
  await page.setViewport(null);
} finally {
  await browser.disconnect();
}
if (failures.length) { console.error(`P-PICKER.FIT1 FAILED: ${failures.length} check(s).`); process.exitCode = 1; }
else console.log("P-PICKER.FIT1 passed: Mode and Thinking are never cut off; a short window scrolls the picker.");
