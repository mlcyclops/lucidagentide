// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_update_1.mjs
//
// P-UPDATE.1 (ADR-0741): real-browser proof for the in-app update card that replaced the native update dialog.
// For the dark and the light theme, in a wide and a narrow window, and for each phase (Download, Verify, Ready),
// it shows the card through the renderer's `window.__lucidUpdateCard(state)` hook (the same call the updater's
// IPC message makes) and proves what the user sees:
//   1. the card is a dialog with an accessible name, inside the window, painted by the theme (dark on dark,
//      light on light), with no em dash in its text;
//   2. the current phase is marked (aria-current="step") and the bar is a progressbar whose value is the fraction;
//   3. every control is a real <button> with an accessible name, the topmost element at its own center
//      (document.elementFromPoint, ADR-0632), and its label sits on one line (invariant 11: a cut label keeps
//      its full text in a tooltip);
//   4. auditBoxes (ADR-0633) finds no touching boxes;
//   5. a real mouse click on a choice hands its index to window.lucid.updateChoice and closes the card.
// The caller owns the page, the engine and the browser; run it against an isolated QA engine or a second
// instance, never a user's working session. The theme and the window size are restored afterwards.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_update_1.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

// "min" is the app window's minWidth x minHeight (main.ts); "narrow" is below it, an extra worst case for the layout.
export const WINDOWS = [{ name: "wide", width: 1440, height: 900 }, { name: "min", width: 940, height: 600 }, { name: "narrow", width: 480, height: 820 }];
export const THEMES = [{ id: "lucid-dark", scheme: "dark" }, { id: "lucid-light", scheme: "light" }, { id: "contrast", scheme: "dark" }];
// The Ready choices are the longest labels updatePrompt (ADR-0574) can produce, so the narrow window is tested
// against the worst case.
export const STATES = [
  { phase: "download", version: "2.9.0", fraction: 0.42, eta: "about 3 min", choices: [] },
  { phase: "verify", version: "2.9.0", fraction: 0.93, eta: "under a minute", choices: [] },
  {
    phase: "ready", version: "2.9.0", fraction: 1, eta: null,
    detail: "2 agents are idle or stuck. A working agent keeps running and picks up the new version when it next starts.",
    choices: [{ label: "Stop 2 idle or stuck agents and restart" }, { label: "Restart and keep every agent" }, { label: "Later" }],
  },
];

export async function verifyUpdateCard(page, { pause: hold = 0 } = {}) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const hasHook = await page.evaluate(() => typeof window.__lucidUpdateCard === "function");
  assert(hasHook, "the renderer has no window.__lucidUpdateCard hook (is the renderer bundle rebuilt?)");
  const startTheme = await page.evaluate(() => document.documentElement.dataset.theme ?? null);
  const results = [];
  const show = (state) => page.evaluate((s) => window.__lucidUpdateCard(s), state);

  // Everything the user sees of the card, measured in the page.
  const probe = () => page.evaluate(() => {
    const card = document.querySelector("#updateCard");
    if (!card) return null;
    const r = card.getBoundingClientRect();
    const shown = r.width > 0 && r.height > 0 && getComputedStyle(card).visibility !== "hidden" && !card.hidden;
    const name = (e) => {
      const by = e.getAttribute("aria-labelledby");
      if (by) return by.split(/\s+/).map((id) => document.getElementById(id)?.textContent ?? "").join(" ").trim();
      return (e.getAttribute("aria-label") || e.textContent || "").trim();
    };
    // the first painted background at or above the card
    let bg = "";
    for (let a = card; a; a = a.parentElement) {
      const c = getComputedStyle(a).backgroundColor;
      if (!/rgba\(\d+, \d+, \d+, 0\)|transparent/.test(c)) { bg = c; break; }
    }
    const [cr, cg, cb] = (bg.match(/[\d.]+/g) ?? ["0", "0", "0"]).map(Number);
    const lum = (0.2126 * cr + 0.7152 * cg + 0.0722 * cb) / 255;
    const controls = [...card.querySelectorAll("button, [role=button], a[href], [tabindex]:not([tabindex='-1'])")].filter((b) => b.getBoundingClientRect().width > 0);
    const buttons = controls.map((b) => {
      const box = b.getBoundingClientRect();
      const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
      // label lines: the distinct line tops of the label's text
      const range = document.createRange();
      range.selectNodeContents(b);
      const tops = new Set([...range.getClientRects()].filter((q) => q.width > 0).map((q) => Math.round(q.top)));
      const cut = b.scrollWidth > b.clientWidth + 1;
      return {
        tag: b.tagName, name: name(b), cls: b.className, top: hit ? b === hit || b.contains(hit) : false,
        hitWhat: hit ? `${hit.tagName}.${hit.className}` : "nothing", lines: tops.size, cut, title: b.getAttribute("title") ?? "",
        text: b.textContent.trim(), inside: box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight,
      };
    });
    const bar = card.querySelector(".upd-bar");
    return {
      shown, role: card.getAttribute("role"), name: name(card), text: card.innerText,
      rect: { top: r.top, left: r.left, right: r.right, bottom: r.bottom }, vw: innerWidth, vh: innerHeight, lum,
      current: [...card.querySelectorAll(".upd-phase[aria-current=step]")].map((p) => p.dataset.phase),
      phases: [...card.querySelectorAll(".upd-phase[data-phase]")].map((p) => p.dataset.phase),
      bar: bar ? { role: bar.getAttribute("role"), now: Number(bar.getAttribute("aria-valuenow")) } : null,
      eta: card.querySelector(".upd-eta")?.textContent.trim() ?? null,
      buttons,
    };
  });

  try {
    for (const theme of THEMES) {
      await page.evaluate((id) => { document.documentElement.dataset.theme = id; }, theme.id);
      for (const win of WINDOWS) {
        await page.setViewport({ width: win.width, height: win.height });
        await pause(300);
        for (const state of STATES) {
          const where = `${theme.id} ${win.name} ${state.phase}`;
          await show(state);
          await pause(350); // the card animates in
          const c = await probe();
          assert(c && c.shown, `${where}: the card is not shown`);
          assert(c.role === "dialog" && c.name, `${where}: the card is not a named dialog (role=${c.role}, name="${c.name}")`);
          assert(c.rect.top >= 0 && c.rect.left >= 0 && c.rect.right <= c.vw + 0.5 && c.rect.bottom <= c.vh + 0.5, `${where}: the card runs off the window ${JSON.stringify(c.rect)} in ${c.vw}x${c.vh}`);
          assert(!c.text.includes("\u2014"), `${where}: the card text has an em dash`);
          assert(c.text.includes(state.version), `${where}: the card does not name version ${state.version}`);
          assert(theme.scheme === "dark" ? c.lum < 0.5 : c.lum > 0.5, `${where}: the card background (luminance ${c.lum.toFixed(2)}) does not follow the ${theme.scheme} theme`);
          assert(["download", "verify", "ready"].every((p) => c.phases.includes(p)), `${where}: phases shown ${c.phases.join(",")}, want download, verify, ready`);
          assert(c.current.length === 1 && c.current[0] === state.phase, `${where}: current phase ${c.current.join(",") || "none"}, want ${state.phase}`);
          assert(c.bar && c.bar.role === "progressbar", `${where}: no .upd-bar progressbar`);
          assert(Math.abs(c.bar.now - Math.round(state.fraction * 100)) <= 1, `${where}: progressbar value ${c.bar.now}, want ${Math.round(state.fraction * 100)}`);
          if (state.eta) assert(c.eta === state.eta, `${where}: ETA reads "${c.eta}", want "${state.eta}"`);
          const choices = c.buttons.filter((b) => b.cls.includes("upd-choice"));
          assert(choices.length === state.choices.length, `${where}: ${choices.length} choice buttons, want ${state.choices.length}`);
          state.choices.forEach((ch, i) => assert(choices[i]?.name === ch.label, `${where}: choice ${i} is named "${choices[i]?.name}", want "${ch.label}"`));
          for (const b of c.buttons) {
            assert(b.tag === "BUTTON", `${where}: control "${b.name}" is a ${b.tag}, not a real button`);
            assert(b.name, `${where}: a ${b.cls} button has no accessible name`);
            assert(b.inside, `${where}: button "${b.name}" is outside the window`);
            assert(b.top, `${where}: button "${b.name}" is covered by ${b.hitWhat}`);
            assert(b.lines <= 1, `${where}: button "${b.name}" wraps onto ${b.lines} lines`);
            assert(!b.cut || b.title === b.text || b.title === b.name, `${where}: button "${b.name}" is cut off without its full label in a tooltip`);
          }
          const boxes = await page.evaluate(auditBoxes, "#updateCard", MIN_GAP);
          assert(boxes.length === 0, `${where}: auditBoxes: ${boxes.join("; ")}`);
          if (hold) await pause(hold); // a recorded take lingers on each state
          results.push({ where, buttons: c.buttons.map((b) => b.name), eta: c.eta, bar: c.bar.now });
        }
        // a real click on the last choice (Later) reaches the main process and closes the card
        const ready = STATES.at(-1);
        await show(ready);
        await pause(350);
        await page.evaluate(() => {
          window.__updChose = undefined;
          try { window.lucid = Object.assign(window.lucid ?? {}, { updateChoice: (i) => { window.__updChose = i; } }); } catch { /* a read-only bridge */ }
        });
        const later = (await page.$$("#updateCard button.upd-choice")).at(-1);
        const box = await later.boundingBox();
        await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
        await pause(350);
        const after = await page.evaluate(() => ({ chose: window.__updChose, card: (() => { const c = document.querySelector("#updateCard"); return !!c && !c.hidden && c.getBoundingClientRect().width > 0; })() }));
        assert(after.chose === ready.choices.length - 1, `${theme.id} ${win.name}: clicking "Later" sent ${after.chose}, want ${ready.choices.length - 1}`);
        assert(!after.card, `${theme.id} ${win.name}: the card stays open after a choice`);
      }
    }
  } finally {
    await page.evaluate(() => window.__lucidUpdateCard?.(null)).catch(() => {});
    await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, startTheme).catch(() => {});
    await page.setViewport(null).catch(() => {});
  }
  return results;
}

if (process.argv[1]?.endsWith("demo_p_update_1.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const r = await verifyUpdateCard(page, { pause: Number(process.env.LUCID_DEMO_HOLD_MS ?? 0) });
    console.log(JSON.stringify(r, null, 2));
    console.log(`P-UPDATE.1 passed: ${r.length} card states (dark, light and contrast; wide, 940x600 and narrow; Download, Verify, Ready); every button is a named real button on top at its center, labels on one line, no touching boxes, a click on Later closes the card.`);
  } finally { await browser.disconnect(); }
}
