// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_792.mjs
//
// Issue #792: the Cmd-K palette input drew the global :focus-visible ring (a 4px-radius accent box hugging the
// placeholder) inside a row that already signals focus by turning its search icon accent. For each theme and
// window size this script opens the palette with real keyboard input and proves:
//   A1 the focused `.pal-input input` has computed box-shadow `none`;
//   A2 `.pal-input .ic` is accent colored while the input is focused (focus still signalled);
//   A3 document.elementFromPoint at the input center hits the input, and typing filters the list;
//   A4 auditBoxes (demo_p_spacing_1.mjs) finds no spacing violation on `.palette`;
//   A5 a Tab-focused button outside the palette keeps the global ring.
// Run against an isolated QA engine only, never a user's working session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:8038/ node desktop/scripts/demo_p_792.mjs
//      (optional LUCID_DEMO_CDP_URL=ws://... to reuse a running browser, LUCID_DEMO_SHOTS=dir to save frames)

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const THEMES = ["lucid-dark", "lucid-light", "contrast"];
export const SIZES = [[1440, 900], [960, 640], [940, 600]];

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
// LUCID_DEMO_SOFT=1 logs failures and keeps going (used to capture every BEFORE frame on the unfixed build).
const assert = (c, m) => { if (c) return; if (process.env.LUCID_DEMO_SOFT) { console.error(`FAIL ${m}`); process.exitCode = 1; } else throw new Error(m); };

async function openPalette(page) {
  if (!(await page.$(".palette"))) await page.keyboard.press("Escape");
  await page.keyboard.down("Meta"); await page.keyboard.press("k"); await page.keyboard.up("Meta");
  await page.waitForFunction(() => { const i = document.querySelector(".pal-input input"); return i && i.getBoundingClientRect().width > 0 && document.activeElement === i; }, { timeout: 4000 })
    .catch(() => { throw new Error("Cmd-K did not open the palette with its input focused"); });
  await pause(250);
}

async function closePalette(page) {
  await page.keyboard.press("Escape");
  await page.waitForFunction(() => { const i = document.querySelector(".pal-input input"); return !i || i.getBoundingClientRect().width === 0; }, { timeout: 3000 }).catch(() => {});
}

/** One theme + size. `shot(name)` is called with the palette open (and again for the neighbour) when set. */
export async function verifyPalette(page, label, shot) {
  await openPalette(page);
  const s = await page.evaluate(() => {
    const i = document.querySelector(".pal-input input");
    const ic = document.querySelector(".pal-input .ic");
    const b = i.getBoundingClientRect();
    const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
    const probe = document.createElement("span"); probe.style.color = "var(--accent-2)"; document.body.append(probe);
    const accent = getComputedStyle(probe).color; probe.remove();
    return { shadow: getComputedStyle(i).boxShadow, ic: ic ? getComputedStyle(ic).color : null, accent, hitInput: hit === i, hit: hit ? `${hit.tagName}.${hit.className}` : "nothing", rows: document.querySelectorAll(".palette [role=option], .palette .pal-item").length };
  });
  if (shot) await shot("palette");
  assert(s.shadow === "none", `${label} A1: focused palette input has box-shadow ${s.shadow}`);
  assert(s.ic && s.ic === s.accent, `${label} A2: search icon ${s.ic} is not --accent-2 ${s.accent}`);
  assert(s.hitInput, `${label} A3: input center hits ${s.hit}`);
  await page.keyboard.type("zzqqxx");
  await pause(200);
  const after = await page.evaluate(() => document.querySelectorAll(".palette [role=option], .palette .pal-item").length);
  assert(after < s.rows || s.rows === 0, `${label} A3: typing did not filter the list (${s.rows} -> ${after})`);
  for (let n = 0; n < 6; n++) await page.keyboard.press("Backspace");
  await pause(150);
  const spacing = await page.evaluate(auditBoxes, ".palette", MIN_GAP);
  assert(spacing.length === 0, `${label} A4: ${spacing.join("; ")}`);
  await closePalette(page);

  // A5: Tab through buttons outside the palette; the global :focus-visible ring must still reach them. Buttons whose
  // own rule replaces box-shadow (e.g. .model-badge) are reported as `ringless` (pre-existing, not caused by #792).
  await page.evaluate(() => { document.activeElement?.blur(); });
  let ring = null; const ringless = new Set();
  for (let n = 0; n < 40 && !ring; n++) {
    await page.keyboard.press("Tab");
    const f = await page.evaluate(() => {
      const a = document.activeElement;
      if (!a || a.tagName !== "BUTTON" || !a.matches(":focus-visible") || a.getBoundingClientRect().width === 0) return null;
      const probe = document.createElement("span"); probe.style.boxShadow = "var(--ring)"; document.body.append(probe);
      const want = getComputedStyle(probe).boxShadow; probe.remove();
      const cs = getComputedStyle(a);
      return { el: `${a.tagName}.${a.className || a.id}`, shadow: cs.boxShadow, ring: cs.boxShadow.includes(want) || cs.outlineStyle !== "none" };
    });
    if (f?.ring) ring = f; else if (f) ringless.add(f.el);
  }
  if (shot) await shot("neighbour");
  assert(ring, `${label} A5: no Tab-focused button shows a focus ring (ringless: ${[...ringless].join(", ")})`);
  return { label, shadow: s.shadow, icon: s.ic, rowsBefore: s.rows, rowsTyped: after, neighbour: ring, ringless: [...ringless] };
}

export async function verifyAll(page, shotsDir) {
  const out = [];
  for (const theme of THEMES) for (const [w, h] of SIZES) {
    await page.setViewport({ width: w, height: h });
    await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
    await pause(300);
    const label = `${theme} ${w}x${h}`;
    const shot = shotsDir ? (name) => page.screenshot({ path: `${shotsDir}/${theme}-${w}x${h}-${name}.png` }) : null;
    out.push(await verifyPalette(page, label, shot));
  }
  return out;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_792.mjs"))) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browser = endpoint
    ? await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null })
    : await puppeteer.launch({ headless: true, executablePath: process.env.CHROME_PATH ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" });
  try {
    const page = await browser.newPage();
    await page.goto(url, { waitUntil: "networkidle2" });
    await pause(1500);
    // First run: dismiss each onboarding modal (role, work email, CUI) by clicking its skip/standard choice, as a user would.
    for (let n = 0, idle = 0; n < 10 && idle < 3; n++) {
      const skip = await page.evaluateHandle(() => [...document.querySelectorAll("button")].find((b) => /^(Skip|No - standard|I.ll do it later)/.test(b.textContent.trim()) && b.getBoundingClientRect().width > 0) ?? null);
      if (!skip.asElement()) { idle++; await pause(800); continue; }
      idle = 0; await skip.asElement().click(); await pause(900);
    }
    await pause(1500);
    const shots = process.env.LUCID_DEMO_SHOTS;
    if (shots) (await import("node:fs")).mkdirSync(shots, { recursive: true });
    console.log(JSON.stringify(await verifyAll(page, shots), null, 2));
    if (!process.exitCode) console.log("#792 passed: palette input has no focus ring, icon signals focus, input hit-testable and filtering, spacing clean, neighbours keep their ring.");
  } finally { endpoint ? await browser.disconnect() : await browser.close(); }
}
