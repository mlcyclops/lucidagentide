// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Standalone real website proof. Serve the website sibling's public directory first.
// Run: node desktop/scripts/demo_p_worlds_3_site.mjs
// LUCID_SITE_URL defaults to http://127.0.0.1:7885/; never deploys or changes site data.
// Optional: LUCID_SITE_CHROME, LUCID_SITE_OUTPUT_DIR.
// Requires the real beta screenshots and /examples/comparison-shopping.html to exist.
// The final run intentionally fails if the example report has not been generated yet.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SECTIONS = ["#beta-2-7-2", "#v272b2", "#coming-next"];
const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 390, height: 844 }];
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const base = process.env.LUCID_SITE_URL || "http://127.0.0.1:7885/";
const output = resolve(process.env.LUCID_SITE_OUTPUT_DIR || "out/demo-p-worlds-3-site");

async function main() {
  await mkdir(output, { recursive: true });
  const browser = await puppeteer.launch({ executablePath: process.env.LUCID_SITE_CHROME || "C:/Program Files/Google/Chrome/Application/chrome.exe", headless: true, defaultViewport: null });
  const page = await browser.newPage();
  const failures = [], pageErrors = [], evidence = [], localResponses = [];
  let current = "startup";
  page.on("pageerror", (error) => pageErrors.push(`${current}: ${error.message}`));
  const check = (condition, message) => { if (!condition) failures.push(`${current}: ${message}`); };
  try {
    for (const size of SIZES) {
      current = size.name;
      await page.setViewport({ width: size.width, height: size.height, deviceScaleFactor: 1 });
      const response = await page.goto(base, { waitUntil: "networkidle2", timeout: 60000 });
      check(response?.ok(), `Website returned HTTP ${response?.status()}: ${base}`);
      await page.evaluate(() => document.fonts.ready);
      for (const selector of SECTIONS) {
        const section = await page.$(selector);
        if (!section) { check(false, `Missing changed section ${selector}; verify the correct website worktree is served`); continue; }
        const images = await section.$$("img");
        if (selector === "#v272b2") check(images.length >= 4, `Expected Reports, Relay, Plugins and Motion application screenshots, found ${images.length}`);
        for (const image of images) {
          await image.evaluate((img) => img.scrollIntoView({ block: "center" }));
          await image.evaluate(async (img) => {
            if (img.complete) return;
            await Promise.race([new Promise((done) => { img.addEventListener("load", done, { once: true }); img.addEventListener("error", done, { once: true }); }), new Promise((done) => setTimeout(done, 10000))]);
          });
          const info = await image.evaluate((img) => ({ src: img.currentSrc || img.src, loaded: img.complete && img.naturalWidth > 0, width: img.naturalWidth, alt: img.alt }));
          check(info.loaded, `${selector}: image did not load: ${info.src}. Generate/copy the actual application capture before final proof.`);
          check(new URL(info.src).origin === new URL(base).origin, `${selector}: screenshot must be local: ${info.src}`);
          check(!!info.alt, `${selector}: image lacks alt text: ${info.src}`);
          const imageIssues = await page.evaluate(auditBoxes, selector, MIN_GAP);
          for (const issue of imageIssues) check(false, `${selector}: auditBoxes: ${issue}`);
        }
        await section.evaluate((element) => element.scrollIntoView({ block: "start" }));
        await pause(450);
        const issues = await page.evaluate(auditBoxes, selector, MIN_GAP);
        for (const issue of issues) check(false, `${selector}: auditBoxes: ${issue}`);
        const overflow = await section.evaluate((root) => [...root.querySelectorAll("*")].filter((e) => {
          const r = e.getBoundingClientRect();
          return r.width > 0 && r.height > 0 && (r.left < -1 || r.right > document.documentElement.clientWidth + 1);
        }).map((e) => ({ tag: e.tagName, class: e.className, text: e.textContent.trim().slice(0, 90), left: e.getBoundingClientRect().left, right: e.getBoundingClientRect().right })).slice(0, 20));
        check(!overflow.length, `${selector}: horizontal overflow: ${JSON.stringify(overflow)}`);
        const screenshot = join(output, `${size.name}-${selector.slice(1)}.png`);
        await section.screenshot({ path: screenshot });
        evidence.push(screenshot);
      }
      const links = await page.evaluate((selectors) => selectors.flatMap((selector) => [...document.querySelectorAll(`${selector} a[href]`)].map((a) => ({ section: selector, text: a.textContent.trim(), href: a.href }))), SECTIONS);
      const assets = links.filter((link) => link.href.includes("/releases/download/"));
      check(assets.length >= 2, "Beta callout needs direct release asset downloads, not only release tag links");
      for (const link of assets) check(link.href.startsWith("https://github.com/mlcyclops/lucidagentide/releases/download/v2.7.2-beta.2/"), `Wrong beta direct asset URL: ${link.href}`);
      for (const name of ["LucidAgent-Setup.exe", "LucidAgent-portable.exe"]) check(assets.some((link) => link.href.endsWith(`/${name}`)), `Missing beta.2 direct asset: ${name}`);
      const report = links.find((link) => new URL(link.href).pathname === "/examples/comparison-shopping.html");
      check(!!report, "Coming-next example report link missing: /examples/comparison-shopping.html");
      for (const href of [...new Set(links.filter((link) => new URL(link.href).origin === new URL(base).origin).map((link) => link.href))]) {
        const result = await page.evaluate(async (url) => {
          const target = new URL(url);
          if (target.hash && target.pathname === location.pathname) return { url, ok: !!document.getElementById(decodeURIComponent(target.hash.slice(1))), status: "anchor" };
          try { const response = await fetch(url, { cache: "no-store" }); return { url, ok: response.ok, status: response.status, type: response.headers.get("content-type") }; }
          catch (error) { return { url, ok: false, status: error.message }; }
        }, href);
        localResponses.push({ size: size.name, ...result });
        check(result.ok, `Local link unavailable (${result.status}): ${href}. Generate the real report before final proof; do not substitute a placeholder.`);
      }
      check(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1), "Page has horizontal overflow");
    }
    failures.push(...pageErrors.map((message) => `Browser pageerror: ${message}`));
    const result = { url: base, evidence, localResponses, failures };
    await writeFile(join(output, "results.json"), JSON.stringify(result, null, 2));
    console.log(JSON.stringify(result, null, 2));
    if (failures.length) throw new Error(`${failures.length} website proof failure(s). See ${join(output, "results.json")} and captured sections.\n${failures.join("\n")}`);
  } catch (error) {
    await page.screenshot({ path: join(output, "failure.png"), fullPage: true }).catch(() => {});
    await writeFile(join(output, "failure.json"), JSON.stringify({ url: base, current, error: error.stack, failures, pageErrors, evidence }, null, 2));
    throw error;
  } finally { await browser.close(); }
}

if (process.argv[1]?.endsWith("demo_p_worlds_3_site.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
