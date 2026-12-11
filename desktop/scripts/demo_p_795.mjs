// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_795.mjs
//
// Issue #795: real-browser regression for the Provider Hub ("Connect a provider") header and body. Before the fix the
// close button used the CSS-less class "icon-btn" (a filled grey default button, unlike every other modal's ghost
// .set-close) and the "Guided setup" button sat flush (0px) under the "New here?" note. For every theme and window
// size this script opens the hub through the command palette with real input and asserts:
//   1. the gap from the note's bottom to the guided-setup button's top is at least 6px;
//   2. #provHubClose is transparent at rest, 30x30, radius 8px like #setClose, and turns var(--bg-3) on hover;
//   3. elementFromPoint at the close's center hits #provHubClose, and clicking it closes the hub;
//   4. auditBoxes (demo_p_spacing_1.mjs) passes on .modal.provhub;
//   5. the close does not overlap the title or description text.
// The caller owns the engine; run it against an isolated QA engine, never a user's working session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8044/ bun desktop/scripts/demo_p_795.mjs
//      (or LUCID_DEMO_CDP_URL=ws://... to attach to a running QA browser instead of launching Chrome headless)

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const THEMES = ["lucid-dark", "lucid-light", "contrast"];
export const SIZES = [[1440, 900], [960, 640], [940, 600]];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/** Load the app in `theme`, past the first-run role picker. */
export async function loadApp(page, url, theme) {
  await page.goto(url, { waitUntil: "networkidle2" });
  await pause(1500);
  // First-run steps (role picker, work email) each offer a "Skip" button; take them in order like a new user.
  for (let i = 0; i < 5; i++) {
    await pause(700);
    const skip = await page.evaluateHandle(() => [...document.querySelectorAll(".modal button")].find((b) => /^(Skip|No - standard use|I'll do it later)/.test(b.textContent.trim()) && b.getBoundingClientRect().width > 0));
    if (!skip.asElement()) break;
    await skip.asElement().click();
  }
  await page.keyboard.press("Escape"); // drop any open popover so the palette shortcut reaches the app
  await pause(300);
  if (theme) await pickTheme(page, theme);
}

/** Pick a theme the way a user does: Settings (rail) > Theme tile. The engine keeps it, so it holds across reloads. */
export async function pickTheme(page, theme) {
  await dismissPopovers(page);
  await page.click('[data-rail="settings"]');
  await page.waitForSelector("#setClose", { visible: true, timeout: 5000 });
  await page.click('[data-set-cat="appearance"]');
  await page.waitForSelector('[data-setcard="theme"]', { visible: true, timeout: 3000 });
  if (!(await page.$eval('[data-sec="theme"]', (s) => s.classList.contains("open")))) await page.click('[data-setcard="theme"]');
  await page.waitForSelector(`[data-theme-pick="${theme}"]`, { visible: true, timeout: 3000 });
  await page.click(`[data-theme-pick="${theme}"]`);
  await page.waitForFunction((t) => document.documentElement.dataset.theme === t, { timeout: 3000 }, theme);
  await pause(300);
  await page.click("#setClose");
  await page.waitForSelector("#setClose", { hidden: true, timeout: 3000 });
}

/** A fresh install opens the model picker by itself once models load; close any open popover like a user would. */
export async function dismissPopovers(page) {
  await pause(1200);
  for (let i = 0; i < 3; i++) {
    const open = await page.evaluate(() => [...document.querySelectorAll(".popover.show")].some((p) => p.getBoundingClientRect().width > 0));
    if (!open) return;
    await page.keyboard.press("Escape");
    await pause(300);
  }
}

/** Open a palette command by its title with real keyboard input. */
export async function runPalette(page, text) {
  await dismissPopovers(page);
  await page.keyboard.down("Meta"); await page.keyboard.press("k"); await page.keyboard.up("Meta");
  await page.waitForFunction(() => { const p = document.querySelector(".palette input"); return p && p.getBoundingClientRect().width > 0; }, { timeout: 3000 });
  await page.keyboard.type(text);
  await pause(250);
  await page.keyboard.press("Enter");
}

// A fresh install pops the model picker on its own once models load, which can steal the palette's focus mid-typing.
// Like a user, press Escape until the screen is clear and try again.
export async function openHub(page) {
  for (let attempt = 1; ; attempt++) {
    await runPalette(page, "Connect a provider").catch(() => {});
    const ok = await page.waitForSelector(".modal.provhub #provHubClose", { visible: true, timeout: 4000 }).then(() => true, () => false);
    if (ok) break;
    if (attempt === 3) throw new Error("the Provider Hub never opened from the palette");
    for (let i = 0; i < 4; i++) { await page.keyboard.press("Escape"); await pause(250); }
  }
  await pause(400); // the modal animates in
}

export async function verifyProvHub(page) {
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const m = await page.evaluate(() => {
    const hub = document.querySelector(".modal.provhub");
    const x = hub.querySelector("#provHubClose");
    const cs = getComputedStyle(x), r = x.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    const guided = [...hub.querySelectorAll(".provhub-sec > .set-note + .prov-row")][0]
      ?? [...hub.querySelectorAll("button")].find((b) => /Guided setup/i.test(b.textContent))?.closest(".prov-row");
    const note = guided?.previousElementSibling;
    // Glyph boxes, not element boxes: the h2 and p are full-width blocks, so only their rendered line boxes count.
    const texts = [...hub.querySelectorAll(".modal-title, .modal-desc")].flatMap((n) => {
      const rg = document.createRange(); rg.selectNodeContents(n);
      return [...rg.getClientRects()].map((b) => ({ t: n.textContent.trim().slice(0, 30), r: b }));
    });
    const overlaps = texts.filter(({ r: b }) => b.width > 0 && !(b.right <= r.left || b.left >= r.right || b.bottom <= r.top || b.top >= r.bottom)).map((o) => o.t);
    return {
      gap: guided && note ? Math.round((guided.getBoundingClientRect().top - note.getBoundingClientRect().bottom) * 10) / 10 : null,
      bg: cs.backgroundColor, radius: cs.borderRadius, w: Math.round(r.width), h: Math.round(r.height), cls: x.className,
      hit: hit === x || x.contains(hit), center: [r.left + r.width / 2, r.top + r.height / 2], overlaps,
      bg3: (() => { const d = document.createElement("i"); d.style.background = "var(--bg-3)"; document.body.append(d); const v = getComputedStyle(d).backgroundColor; d.remove(); return v; })(),
    };
  });
  const audit = await page.evaluate(auditBoxes, ".modal.provhub", MIN_GAP);
  await page.mouse.move(m.center[0], m.center[1]);
  await pause(300);
  const hoverBg = await page.$eval("#provHubClose", (x) => getComputedStyle(x).backgroundColor);
  const out = { ...m, hoverBg, audit: audit.issues ?? audit };
  assert(m.gap !== null && m.gap >= 6, `1 gap note->guided button ${m.gap}px < 6`);
  assert(/rgba\(0, 0, 0, 0\)|transparent/.test(m.bg) && m.radius === "8px" && m.w === 30 && m.h === 30, `2 close chrome bg=${m.bg} radius=${m.radius} ${m.w}x${m.h} class=${m.cls}`);
  assert(hoverBg === m.bg3, `2 hover bg ${hoverBg} != --bg-3 ${m.bg3}`);
  assert(m.hit, "3 elementFromPoint at close center misses #provHubClose");
  const issues = Array.isArray(out.audit) ? out.audit : [];
  assert(issues.length === 0, `4 auditBoxes: ${JSON.stringify(issues).slice(0, 400)}`);
  assert(m.overlaps.length === 0, `5 close overlaps text: ${m.overlaps.join(", ")}`);
  await page.mouse.click(m.center[0], m.center[1]);
  await page.waitForFunction(() => !document.querySelector(".modal.provhub"), { timeout: 3000 }).catch(() => { throw new Error("3 clicking close did not close the hub"); });
  return out;
}

if (import.meta.main || process.argv[1]?.endsWith("demo_p_795.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = process.env.LUCID_DEMO_CDP_URL
    ? await puppeteer.connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL })
    : await puppeteer.launch({ executablePath: process.env.CHROME_PATH ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", headless: true });
  let failed = 0;
  try {
    for (const theme of THEMES) for (const [w, h] of SIZES) {
      const page = await browser.newPage();
      await page.setViewport({ width: w, height: h });
      try {
        await loadApp(page, url, theme);
        await openHub(page);
        const r = await verifyProvHub(page);
        console.log(`PASS ${theme} ${w}x${h} gap=${r.gap} bg=${r.bg} hover=${r.hoverBg}`);
      } catch (e) { failed++; console.log(`FAIL ${theme} ${w}x${h}: ${e.message}`); if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/fail-${theme}-${w}x${h}.png` }).catch(() => {}); }
      finally { await page.close(); }
    }
  } finally { process.env.LUCID_DEMO_CDP_URL ? await browser.disconnect() : await browser.close(); }
  if (failed) { console.log(`#795 demo: ${failed} case(s) failed`); process.exit(1); }
  console.log("#795 demo passed: Provider Hub close is the ghost .set-close and the guided setup button clears the note, in every theme and size.");
}
