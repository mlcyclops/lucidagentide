// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_776.mjs
//
// Issue #776: the Agents rail tile captions (an Agent's name, "Add agent") and the floating Agent's name above the
// composer were 7.5px to 8px at 2.1 to 2.4:1. Against a running QA engine this script proves, in the page the user sees:
//   A1  the add tile reads "Add agent" as rendered text (innerText, so a text-transform trick does not pass);
//   A2  every caption is >= 10px and >= 4.5:1 against its composited background on every theme;
//   A3  the Agent name caption shows at least as many characters as LUCID_776_BASE recorded for the same name,
//       and a truncated name carries the full name in a title attribute or the app tooltip (data-tip title);
//   A4  the composer Agent name (.abd-name) passes the same size and contrast bar;
//   A5  each caption is one line with an ellipsis, elementFromPoint at each tile hits that tile, auditBoxes from
//       demo_p_spacing_1.mjs finds no touching boxes in the rail, and the rail and tile boxes match the base.
//   A6  an idle tile's working LED is off at rest;
//   A7  an idle tile's frame (border, background) is dimmed at rest versus hovered, and with LUCID_776_BASE from
//       master it matches master's dimmed frame within 6/255 per channel, sampled from a real screenshot.
// Contrast is measured with ancestor opacity off (hovered rail) and also reported at rest (the dimmed idle rail).
// Themes are switched by setting <html data-theme>, the attribute applyTheme() writes; the original is restored.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ [LUCID_776_BASE=base.json] \
//      [LUCID_776_OUT=out.json] node desktop/scripts/demo_p_776.mjs
// against an isolated QA engine with the Agents rail showing, never a user's working session.

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

import { readFileSync } from "node:fs";

// Every theme id in desktop/renderer/theme.ts, read from the source so a theme added later is covered.
const THEMES = [...readFileSync(new URL("../renderer/theme.ts", import.meta.url), "utf8")
  .split("export const THEMES")[1].matchAll(/^ {4}id: "([a-z0-9-]+)"/gm)].map((m) => m[1]);
if (THEMES.length < 2) throw new Error(`demo_p_776: read ${THEMES.length} themes from theme.ts`);
const SIZES = [[1440, 900], [960, 640], [940, 600]];

/** Runs in the page: size, contrast, fit and hit-test facts for every caption under test. */
function measure() {
  const cv = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const rgba = (c) => { cv.clearRect(0, 0, 1, 1); cv.fillStyle = "#000"; cv.fillStyle = c; cv.fillRect(0, 0, 1, 1); const d = cv.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255]; };
  const over = (top, under) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
  const lum = (c) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]); };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  // The background a caption is painted on: every ancestor's background composited from the page up. `rest` applies
  // ancestor opacity (the idle rail dims tiles to .55), `hover` ignores it.
  const ctx = (el) => {
    const chain = [];
    for (let a = el; a; a = a.parentElement) chain.push(a);
    let bg = [0, 0, 0, 1], bgRest = [0, 0, 0, 1];
    const root = getComputedStyle(document.documentElement).backgroundColor;
    const body = getComputedStyle(document.body).backgroundColor;
    for (const c of [root, body]) { const v = rgba(c); if (v[3] > 0) { bg = over(v, bg); bgRest = over(v, bgRest); } }
    let restOpacity = 1;
    for (const a of chain.slice().reverse()) {
      const s = getComputedStyle(a);
      if (a === document.documentElement || a === document.body) continue;
      const v = rgba(s.backgroundColor);
      const o = Number(s.opacity);
      if (v[3] > 0) { bg = over(v, bg); bgRest = over([v[0], v[1], v[2], v[3] * restOpacity * o], bgRest); }
      restOpacity *= o;
    }
    const fg = rgba(getComputedStyle(el).color);
    const fgHover = over(fg, bg);
    const fgRest = over([fg[0], fg[1], fg[2], fg[3] * restOpacity], bgRest);
    return { hover: +ratio(fgHover, bg).toFixed(2), rest: +ratio(fgRest, bgRest).toFixed(2), restOpacity: +restOpacity.toFixed(2) };
  };
  // How many characters of `text` the box shows: the longest prefix that fits with its ellipsis.
  const shown = (el, text) => {
    const s = getComputedStyle(el);
    cv.font = `${s.fontStyle} ${s.fontWeight} ${s.fontSize} ${s.fontFamily}`;
    cv.letterSpacing = s.letterSpacing === "normal" ? "0px" : s.letterSpacing;
    const shownText = s.textTransform === "uppercase" ? text.toUpperCase() : text;
    const w = el.clientWidth - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight);
    if (cv.measureText(shownText).width <= w + 0.5) return shownText.length;
    let n = shownText.length;
    while (n > 0 && cv.measureText(shownText.slice(0, n) + "\u2026").width > w + 0.5) n--;
    return n;
  };
  const caption = (el, tile) => {
    const s = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const text = el.textContent.trim();
    const lineH = parseFloat(s.lineHeight) || parseFloat(s.fontSize) * 1.2;
    const t = tile?.getBoundingClientRect();
    const hit = t ? document.elementFromPoint(t.left + t.width / 2, t.top + t.height / 2) : null;
    return {
      text, rendered: el.innerText.trim(), px: parseFloat(s.fontSize), weight: s.fontWeight, tracking: s.letterSpacing, transform: s.textTransform,
      color: s.color, contrast: ctx(el), chars: shown(el, text), lines: Math.round(r.height / lineH),
      nowrap: s.whiteSpace === "nowrap" || s.whiteSpace === "pre", ellipsis: s.textOverflow === "ellipsis",
      title: el.getAttribute("title") ?? tile?.getAttribute("title") ?? ((tile ?? el).closest("[data-tip]") ?? tile?.querySelector("[data-tip]"))?.getAttribute("data-tip")?.split("|")[0] ?? null,
      box: { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) },
      tile: t ? { x: Math.round(t.left), y: Math.round(t.top), w: Math.round(t.width), h: Math.round(t.height) } : null,
      hit: t ? !!hit && tile.contains(hit) : null,
    };
  };
  const host = document.querySelector(".agr-view");
  const rail = host?.getBoundingClientRect();
  const tiles = [...document.querySelectorAll(".agr-list .agr-tile")].filter((t) => t.getBoundingClientRect().width > 0);
  const abd = [...document.querySelectorAll(".abd-host:not([hidden]) .abd-name")].filter((n) => n.getBoundingClientRect().width > 0);
  return {
    theme: document.documentElement.dataset.theme, vw: innerWidth, vh: innerHeight,
    rail: rail ? { x: Math.round(rail.left), w: Math.round(rail.width), h: Math.round(rail.height) } : null,
    tiles: tiles.map((t) => ({ add: t.matches(".agr-add"), work: t.matches(".work"), led: t.querySelector(".agr-led") ? Number(getComputedStyle(t.querySelector(".agr-led")).opacity) : null, ...caption(t.querySelector(".l"), t) })),
    composer: abd.map((n) => caption(n, n.closest(".abd-host")?.querySelector(".abd"))),
  };
}

/** A7: the idle tiles' painted frame (top border centre, left padding at mid height) read from a real screenshot. */
async function frameSample(page) {
  const rects = await page.evaluate(() => [...document.querySelectorAll(".agr-list .agr-tile:not(.work):not(.hot):not(.agr-add)")]
    .map((t) => { const r = t.getBoundingClientRect(); return { text: t.querySelector(".l")?.textContent.trim() ?? "", x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) }; })
    .filter((r) => r.w > 0));
  const out = [];
  for (const r of rects) {
    const png = await page.screenshot({ encoding: "base64", clip: { x: r.x, y: r.y, width: r.w, height: r.h, scale: 1 } });
    const px = await page.evaluate(async (src, pts, cssW) => {
      const img = new Image(); img.src = `data:image/png;base64,${src}`; await img.decode();
      const c = document.createElement("canvas"); c.width = img.width; c.height = img.height;
      const g = c.getContext("2d"); g.drawImage(img, 0, 0);
      const k = img.width / cssW; // device pixels per CSS pixel in the capture
      return pts.map(([x, y]) => [...g.getImageData(Math.floor(x * k), Math.floor(y * k), 1, 1).data.slice(0, 3)]);
    }, png, [[Math.floor(r.w / 2), 0], [2, Math.floor(r.h / 2)]], r.w);
    out.push({ text: r.text, border: px[0], bg: px[1] });
  }
  return out;
}

export async function verify776(page, base = null) {
  const fails = [];
  const check = (ok, msg) => { if (!ok) fails.push(msg); };
  const startTheme = await page.evaluate(() => document.documentElement.dataset.theme);
  const perTheme = [];
  try {
    for (const theme of THEMES) {
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
      await new Promise((r) => setTimeout(r, 120));
      perTheme.push(await page.evaluate(measure));
    }
  } finally {
    await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, startTheme);
  }
  await page.mouse.move(1, 1); // rest: the rail is not hovered
  await new Promise((r) => setTimeout(r, 250));
  const now = await page.evaluate(measure);
  const audit = await page.evaluate(auditBoxes, ".agr-view", MIN_GAP);
  const frame = await frameSample(page);
  const railBox = await page.evaluate(() => { const r = document.querySelector(".agr-view")?.getBoundingClientRect(); return r ? [r.left + r.width / 2, r.bottom - 4] : null; });
  let frameHover = [];
  if (railBox) { await page.mouse.move(...railBox); await new Promise((r) => setTimeout(r, 400)); frameHover = await frameSample(page); await page.mouse.move(1, 1); await new Promise((r) => setTimeout(r, 400)); }

  check(now.tiles.length >= 2, `A0 expected an Agent tile and the add tile, found ${now.tiles.length}`);
  const add = now.tiles.find((t) => t.add);
  check(add?.rendered === "Add agent", `A1 add tile renders "${add?.rendered}", want "Add agent"`);
  check(add?.text === "Add agent", `A1 add tile source text is "${add?.text}", want "Add agent" (no text-transform trick)`);
  check(now.composer.length >= 1, "A4 no Agent name shown above the composer (.abd-name)");
  for (const m of perTheme) {
    for (const c of [...m.tiles, ...m.composer]) {
      const where = `${m.theme} "${c.text.slice(0, 16)}"`;
      check(c.px >= 10, `A2/A4 ${where} is ${c.px}px (< 10)`);
      check(c.contrast.rest >= 4.5, `A2/A4 ${where} contrast at rest ${c.contrast.rest}:1 (< 4.5; ${c.contrast.hover}:1 hovered)`);
    }
  }
  for (const c of [...now.tiles, ...now.composer]) {
    check(c.lines === 1, `A5 "${c.text.slice(0, 16)}" wraps to ${c.lines} lines`);
    check(c.nowrap && c.ellipsis, `A5 "${c.text.slice(0, 16)}" is not nowrap + ellipsis (${c.nowrap}/${c.ellipsis})`);
    if (c.chars < c.text.length) check(c.title === c.text, `A3 "${c.text.slice(0, 16)}" is truncated to ${c.chars} chars with no full-name title`);
  }
  for (const t of now.tiles.filter((x) => !x.work && x.led !== null)) check(t.led === 0, `A6 idle tile "${t.text.slice(0, 16)}" shows its working LED at rest (opacity ${t.led})`);
  for (const t of now.tiles) check(t.hit, `A5 elementFromPoint at the center of tile "${t.text.slice(0, 16)}" does not hit the tile`);
  check(audit.length === 0, `A5 auditBoxes: ${audit.join("; ")}`);
  const near = (a, b) => a.every((v, i) => Math.abs(v - b[i]) <= 6);
  check(frame.length >= 1, "A7 no idle Agent tile to sample");
  for (const f of frame) {
    const h = frameHover.find((x) => x.text === f.text);
    const same = (a, c) => a.every((v, i) => Math.abs(v - c[i]) <= 1);
    if (h) check(!(same(f.border, h.border) && same(f.bg, h.bg)), `A7 idle tile "${f.text.slice(0, 16)}" frame not dimmed at rest (border ${f.border} bg ${f.bg} = hovered ${h.border} / ${h.bg})`);
    if (base) check(Array.isArray(base.frame), "A7 LUCID_776_BASE has no frame samples; produce it with this script on master");
    // match by name, else by position: master served from a differently named folder gives the tile another name
    const b = base?.frame?.find((x) => x.text === f.text) ?? base?.frame?.[frame.indexOf(f)];
    if (base?.frame) check(!!b, `A7 idle tile "${f.text.slice(0, 16)}" has no master frame sample to compare with`);
    if (b) check(near(f.border, b.border) && near(f.bg, b.bg), `A7 idle tile "${f.text.slice(0, 16)}" frame at rest border ${f.border} bg ${f.bg}, master ${b.border} / ${b.bg}`);
  }
  if (base) {
    for (const t of now.tiles.filter((x) => !x.add)) {
      const b = base.now.tiles.find((x) => !x.add && x.text === t.text);
      if (b) check(t.chars >= b.chars, `A3 "${t.text.slice(0, 16)}" shows ${t.chars} chars, base showed ${b.chars}`);
    }
    for (const c of now.composer) {
      const b = base.now.composer.find((x) => x.text === c.text);
      if (b) check(c.chars >= b.chars, `A3/A4 composer "${c.text.slice(0, 16)}" shows ${c.chars} chars, base showed ${b.chars}`);
    }
    if (base.now.rail && now.rail && base.now.vw === now.vw) check(base.now.rail.w === now.rail.w && base.now.rail.x === now.rail.x, `A5 rail moved: base ${JSON.stringify(base.now.rail)} now ${JSON.stringify(now.rail)}`);
    if (base.now.vw === now.vw) now.tiles.forEach((t, i) => { const b = base.now.tiles[i]; if (b && t.tile && b.tile) check(t.tile.x === b.tile.x && t.tile.w === b.tile.w, `A5 tile ${i} moved or resized horizontally: base ${JSON.stringify(b.tile)} now ${JSON.stringify(t.tile)}`); });
  }
  return { fails, now, audit, frame, frameHover, perTheme: perTheme.map((m) => ({ theme: m.theme, captions: [...m.tiles, ...m.composer].map((c) => ({ text: c.text.slice(0, 20), px: c.px, hover: c.contrast.hover, rest: c.contrast.rest })) })) };
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_776.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const fs = await import("node:fs");
  const base = process.env.LUCID_776_BASE ? JSON.parse(fs.readFileSync(process.env.LUCID_776_BASE, "utf8")) : null;
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No existing QA page at ${url}`);
    const all = {}, fails = [];
    for (const [width, height] of SIZES) {
      await page.setViewport({ width, height });
      await new Promise((r) => setTimeout(r, 300));
      const res = await verify776(page, base?.[`${width}x${height}`] ?? null);
      all[`${width}x${height}`] = res;
      fails.push(...res.fails.map((f) => `${width}x${height} ${f}`));
      console.log(JSON.stringify({ size: `${width}x${height}`, now: res.now, audit: res.audit }, null, 2));
    }
    if (process.env.LUCID_776_OUT) fs.writeFileSync(process.env.LUCID_776_OUT, JSON.stringify(all, null, 2));
    if (fails.length) { console.error(`#776 FAILED (${fails.length}):\n- ${fails.join("\n- ")}`); process.exitCode = 1; }
    else console.log(`#776 passed: Agents rail and composer Agent captions are >= 10px, >= 4.5:1 on ${THEMES.length} themes at 3 sizes, idle LEDs off at rest, one line, and show as much of the name as before.`);
  } finally { await browser.disconnect(); }
}
