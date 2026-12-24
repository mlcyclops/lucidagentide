// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_cuisession_1.mjs
//
// Real-browser check of the titlebar CUI/Search toggle (ADR-0219): a mode change names the session whose mode the
// window read, so the engine never has to guess which session is meant when the request arrives.
// The script answers three reads itself (/api/asksage says lockdown is on, /api/managed is left alone,
// /api/session-mode names session "sess-A") and records every POST to /api/session-mode. With real mouse input it:
//   1. presses "Search": the warning opens, and "No - enable Search" is the topmost element at its center;
//   2. presses "No - enable Search": the POST is { mode: "search", id: "sess-A" };
//   3. presses "CUI": the POST is { mode: "cui", id: "sess-A" };
//   4. runs auditBoxes (demo_p_spacing_1.mjs) over the warning.
// The caller owns the engine; run against an isolated QA engine, never a user's working session.
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:<port>/ [LUCID_DEMO_CDP_URL=ws://...] node desktop/scripts/demo_p_cuisession_1.mjs
//      (no CDP URL: launches headless Chrome from LUCID_DEMO_CHROME)

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const SESSION = "sess-A";

/** Drives the toggle on `page` (not yet at the app URL) and returns every failed criterion. */
export async function verifyCuiSession(page, url) {
  const fails = [];
  const check = (ok, msg) => { if (!ok) fails.push(msg); };
  const posts = [];
  const json = (data) => ({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true, data }) });
  await page.setRequestInterception(true);
  page.on("request", (req) => {
    const path = new URL(req.url()).pathname;
    if (path === "/api/asksage" && req.method() === "GET") {
      return void req.respond(json({ configured: true, base: "", only: true, limit: 0, datasets: [], queryModel: "", persona: "" }));
    }
    if (path === "/api/session-mode") {
      if (req.method() !== "POST") return void req.respond(json({ id: SESSION, mode: "cui" }));
      const body = JSON.parse(req.postData() || "{}");
      posts.push(body);
      return void req.respond(json({ id: body.id ?? "whichever is open", mode: body.mode }));
    }
    void req.continue();
  });
  await page.goto(url, { waitUntil: "networkidle2" });
  // First-run gates and the consent banner of lockdown: press each with a real click.
  const visible = () => page.evaluate(() => {
    const t = document.querySelector("#modeToggle");
    if (!t || t.hidden) return false;
    const r = t.getBoundingClientRect();
    return r.width > 0 && t.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
  });
  for (let i = 0; i < 80 && !(await visible()); i++) {
    const b = await page.evaluate(() => {
      const n = [...document.querySelectorAll(".modal-ov button, .modal-ov [role=button], .fb [data-ok], [data-gov=no]")].find((x) => /^(Skip|No - standard use|I'll do it later|OK - I Agree)/.test(x.textContent.trim()) && x.getBoundingClientRect().width > 0);
      if (!n) return null;
      const r = n.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    if (b) await page.mouse.click(b.x, b.y);
    await pause(500);
  }
  check(await visible(), "the CUI/Search toggle never showed");
  if (fails.length) return { fails, posts };

  // Where `sel` is, and whether it is the topmost element there.
  const at = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    const r = n.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, top: hit === n || n.contains(hit) };
  }, sel);
  const press = async (sel) => {
    const p = await at(sel);
    check(!!p && p.top, `${sel} is missing or covered at its center`);
    if (p) await page.mouse.click(p.x, p.y);
    await pause(400);
  };

  await press('#modeToggle .mode-seg[data-mode="search"]');
  check(posts.length === 0, `Search was sent before the warning was answered: ${JSON.stringify(posts)}`);
  const audit = await page.evaluate(auditBoxes, ".fb.prompt", MIN_GAP);
  check(audit.length === 0, `auditBoxes: ${audit.join("; ")}`);
  await press(".fb.prompt [data-no]");
  check(JSON.stringify(posts) === JSON.stringify([{ mode: "search", id: SESSION }]), `the change to Search did not name its session: ${JSON.stringify(posts)}`);
  check(await page.evaluate(() => document.querySelector('#modeToggle .mode-seg[data-mode="search"]').classList.contains("on")), "Search does not show as on");

  await press('#modeToggle .mode-seg[data-mode="cui"]');
  check(JSON.stringify(posts[1]) === JSON.stringify({ mode: "cui", id: SESSION }), `the change back to CUI did not name its session: ${JSON.stringify(posts)}`);
  return { fails, posts };
}

if (process.argv[1]?.endsWith("demo_p_cuisession_1.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const cdp = process.env.LUCID_DEMO_CDP_URL;
  const chrome = process.env.LUCID_DEMO_CHROME;
  if (!cdp && !chrome) throw new Error("Set LUCID_DEMO_CDP_URL or LUCID_DEMO_CHROME.");
  const browser = cdp
    ? await puppeteer.connect({ browserWSEndpoint: cdp, defaultViewport: null })
    : await puppeteer.launch({ headless: true, executablePath: chrome });
  try {
    for (const [width, height] of [[1440, 900], [940, 600]]) {
      const page = await browser.newPage();
      await page.setViewport({ width, height });
      const { fails, posts } = await verifyCuiSession(page, url);
      if (process.env.LUCID_DEMO_FAILSHOT && fails.length) await page.screenshot({ path: process.env.LUCID_DEMO_FAILSHOT });
      await page.close();
      console.log(`${fails.length ? "FAIL" : "PASS"} ${width}x${height} ${JSON.stringify(posts)}`);
      if (fails.length) { console.error(fails.join("\n")); process.exitCode = 1; }
    }
    if (!process.exitCode) console.log("demo_p_cuisession_1: PASS");
  } finally { cdp ? await browser.disconnect() : await browser.close(); }
}
