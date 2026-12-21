// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_793_sysres.mjs
//
// Issue #793: real-browser regression for the System resources modal (Palette > Open System resources).
// For each theme (default, light, contrast) and window size (1440x900, 960x640, 940x600) it opens the modal
// through the palette with real input and asserts what the user sees:
//   1. bordered process rows sit >= 6px apart (ADR-0633);
//   2. every process name carries a title tooltip with its full name, and its count badge is not clipped;
//   3. CPU time cells are filled, or the CPU column (header and cells) is absent;
//   4. the header title is vertically centered on the Refresh button, and Refresh is the topmost element at
//      its own center (document.elementFromPoint) and re-samples when clicked;
//   5. auditBoxes (demo_p_spacing_1.mjs) finds no spacing violation inside the modal.
// Screenshots land in LUCID_DEMO_SHOTS (default /tmp/demo_793_sysres).
//
// Run against an isolated QA engine (HOME=$(mktemp -d) PORT=8040 bun run desktop/dev.ts), never a user session:
//   LUCID_DEMO_URL=http://127.0.0.1:8040/ node desktop/scripts/demo_793_sysres.mjs
// Uses LUCID_DEMO_CDP_URL when set, else launches headless Chromium (LUCID_DEMO_CHROME or Playwright's cache).

import { existsSync, mkdirSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const THEMES = [["default", "lucid-dark"], ["light", "lucid-light"], ["contrast", "contrast"]];
export const SIZES = [[1440, 900], [960, 640], [940, 600]];

/** Opens the modal via the palette on `page`; returns the list of failures for the current theme and size. */
export async function verifySysres(page, label, shots) {
  const pause = (ms) => new Promise((r) => setTimeout(r, ms));
  const fails = [];
  await page.keyboard.press("Escape");
  await page.evaluate(() => document.querySelector("#sysresModal")?.remove());
  await page.click("#railCmd");
  await pause(300);
  await page.keyboard.type("Open System resources");
  await pause(300);
  await page.keyboard.press("Enter");
  await page.waitForSelector("#sysresModal .sysres-modal", { visible: true, timeout: 8000 }).catch(async (e) => {
    if (shots) await page.screenshot({ path: join(shots, `${label}-open-failed.png`) });
    throw e;
  });
  await pause(400);
  const m = await page.evaluate((minGap) => {
    const rows = [...document.querySelectorAll("#sysresModal .sysres-row")];
    const gaps = rows.slice(1).map((r, i) => r.getBoundingClientRect().top - rows[i].getBoundingClientRect().bottom);
    const names = [...document.querySelectorAll("#sysresModal .sysres-name")];
    const untitled = names.filter((n) => !((n.getAttribute("title") || n.querySelector("[title]")?.getAttribute("title")) || "").trim()).map((n) => n.textContent.trim());
    const clipped = names.flatMap((n) => {
      const c = n.querySelector(".sysres-count");
      if (!c) return [];
      const a = n.getBoundingClientRect(), b = c.getBoundingClientRect();
      return b.right > a.right + 0.5 || b.left < a.left - 0.5 ? [n.textContent.trim()] : [];
    });
    const cpus = [...document.querySelectorAll("#sysresModal .sysres-cpu")];
    const head = [...document.querySelectorAll("#sysresModal .sysres-head > span")].map((s) => s.textContent.trim());
    const cpuHead = head.some((t) => /cpu/i.test(t));
    const blankCpu = cpus.filter((c) => !c.textContent.trim()).length;
    const title = document.querySelector("#sysresModal .sysres-h > span").getBoundingClientRect();
    const btn = document.querySelector("#sysresModal [data-sys-refresh]");
    const br = btn.getBoundingClientRect();
    const hit = document.elementFromPoint(br.left + br.width / 2, br.top + br.height / 2);
    return {
      rows: rows.length, minGap: gaps.length ? Math.min(...gaps) : null, untitled, clipped,
      cpuHead, cpus: cpus.length, blankCpu, head,
      titleMid: (title.top + title.bottom) / 2, btnMid: (br.top + br.bottom) / 2, titleH: title.height, btnH: br.height,
      refreshHit: !!hit && btn.contains(hit),
    };
  }, MIN_GAP);
  if (m.rows < 1) fails.push("no process rows");
  if (m.minGap !== null && m.minGap < MIN_GAP) fails.push(`row gap ${m.minGap}px < ${MIN_GAP}px`);
  if (m.untitled.length) fails.push(`names without title: ${m.untitled.slice(0, 3).join(", ")}`);
  if (m.clipped.length) fails.push(`count badge clipped: ${m.clipped.slice(0, 3).join(", ")}`);
  if (m.cpuHead || m.cpus) {
    if (m.blankCpu) fails.push(`${m.blankCpu}/${m.cpus} CPU cells blank`);
    if (!m.cpuHead) fails.push("CPU cells without a CPU header");
  }
  if (Math.abs(m.titleMid - m.btnMid) > 1.5) fails.push(`title center ${m.titleMid.toFixed(1)} vs Refresh ${m.btnMid.toFixed(1)}`);
  if (!m.refreshHit) fails.push("Refresh is covered at its center");
  for (const v of await page.evaluate(auditBoxes, "#sysresModal .sysres-modal", MIN_GAP)) fails.push(`auditBoxes: ${v}`);
  if (shots) await page.screenshot({ path: join(shots, `${label}.png`) });
  // Refresh re-samples and keeps the rows
  const b = await (await page.$("#sysresModal [data-sys-refresh]")).boundingBox();
  await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
  await pause(1500);
  if (!(await page.$$("#sysresModal .sysres-row")).length) fails.push("no rows after Refresh");
  await page.keyboard.press("Escape");
  return { label, metrics: m, fails };
}

function chromePath() {
  if (process.env.LUCID_DEMO_CHROME) return process.env.LUCID_DEMO_CHROME;
  const cache = join(homedir(), "Library/Caches/ms-playwright");
  const dir = existsSync(cache) ? readdirSync(cache).filter((d) => d.startsWith("chromium_headless_shell-")).sort().pop() : null;
  if (!dir) throw new Error("Set LUCID_DEMO_CHROME or LUCID_DEMO_CDP_URL");
  const base = join(cache, dir);
  return join(base, readdirSync(base).find((d) => d.startsWith("chrome-headless-shell")), "chrome-headless-shell");
}

if (process.argv[1]?.endsWith("demo_793_sysres.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const shots = process.env.LUCID_DEMO_SHOTS || "/tmp/demo_793_sysres";
  mkdirSync(shots, { recursive: true });
  const { default: puppeteer } = await import("puppeteer-core");
  const cdp = process.env.LUCID_DEMO_CDP_URL;
  const browser = cdp ? await puppeteer.connect({ browserWSEndpoint: cdp, defaultViewport: null })
    : await puppeteer.launch({ executablePath: chromePath(), headless: true, args: ["--no-sandbox"] });
  const page = await browser.newPage();
  const results = [];
  try {
    for (const [w, h] of SIZES) {
      await page.setViewport({ width: w, height: h });
      await page.goto(url, { waitUntil: "networkidle2" });
      await page.waitForSelector("#railCmd", { visible: true, timeout: 20000 });
      // fresh QA HOME: first-run prompts cover the app (role picker, CUI question); take the plain answers
      for (let i = 0; i < 5; i++) {
        const hit = await page.evaluate(() => {
          const b = [...document.querySelectorAll("button")].find((x) => /^(Skip|No - standard|I'll do it later|Got it)/.test(x.textContent.trim()) && x.getBoundingClientRect().width > 0);
          b?.click();
          return !!b;
        });
        await new Promise((r) => setTimeout(r, 600));
        if (!hit) break;
      }
      for (const [name, id] of THEMES) {
        await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, id);
        results.push(await verifySysres(page, `${name}-${w}x${h}`, shots));
      }
    }
  } finally { await page.close().catch(() => {}); cdp ? await browser.disconnect() : await browser.close(); }
  const bad = results.filter((r) => r.fails.length);
  for (const r of results) console.log(`${r.fails.length ? "FAIL" : "ok  "} ${r.label}${r.fails.length ? `: ${r.fails.join("; ")}` : ""}`);
  console.log(`sample metrics: ${JSON.stringify(results[0]?.metrics)}`);
  if (bad.length) { console.log(`#793 sysres: ${bad.length}/${results.length} states failed`); process.exit(1); }
  console.log(`#793 sysres passed: ${results.length} states (3 themes x 3 sizes), screenshots in ${shots}`);
}
