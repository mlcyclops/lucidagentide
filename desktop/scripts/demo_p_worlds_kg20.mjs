// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg20.mjs - P-WORLDS.KG20 (ADR-0735): the Knowledge World's picture tour, driven like a
// new user and a returning user in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser (the demo resets and writes the tour's seen record).
// Run desktop/scripts/capture_kgw_tour.mjs first (the pictures it writes are what the demo checks are served).
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg20] node desktop/scripts/demo_p_worlds_kg20.mjs
//
// Proves on the sample grove (?kgwDemo=1):
//   - a new user (no seen record in the engine or the page): the world opens, and while the View menu is open the tour
//     waits; once the menu closes the tour opens by itself over the drawn world, at the collage of the ultimate catches,
//     focus inside it; Next (hit-tested), the arrow keys, Home and End, a dot and a filmstrip thumbnail move it; the
//     arrows do not walk the avatar; only the current picture and its neighbors were asked for; no broken image; Tab
//     and Shift+Tab stay inside; Esc closes it (the world stays) and focus goes back; the seen record is written and the
//     New dot is off; the Tour button and the View menu's item open it again (focus back on each); a picture that does
//     not load shows the quiet placeholder; closed and opened again the world does not show the tour by itself;
//   - every slide's picture and thumbnail is served as WEBP within the size budget, manifest.json lists every slide;
//   - a returning user (seen record from an older release): no tour by itself, the Tour button's New dot, the tour
//     opens at the first new slide with What's new on, All shows every slide on the same picture;
//   - wide (1600x1000) and narrow (1100x800): auditBoxes clean on the dialog, every label on one line.
// The served bundle carries the tour (markers); no page error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const WIDE = { name: "wide", width: 1600, height: 1000 };
const NARROW = { name: "narrow", width: 1100, height: 800 };
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-tour", "lucid.kgw.tour.v1", "data-kgw-tour", "What's new", "Take the picture tour", "The ultimate catches"];
const TOUR_KEY = "lucid.kgw.tour.v1";
/** The pictures' budget (capture_kgw_tour.mjs): each at most 90 KB, all of them about 1.2 MB. */
const PICTURE_MAX = 90 * 1024;
const TOTAL_MAX = Math.round(1.25 * 1024 * 1024);
const ONE_LINE = ".kgw-tour-title, .kgw-tour-count, .kgw-tour-chip, .kgw-tour-tag, .kgw-tour-st, .kgw-tour-ver, .kgw-tour-line, .kgw-tour-tname, .kgw-tour-ph-t, .kgw-tour-ph-k";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** The engine's UI token (the page's meta), for its preference route. */
async function engineToken(base) {
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), `${base} is not a loopback QA engine; refusing to change its preferences`);
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  return token;
}

export async function verifyKg20(page, base, outputDir) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  const results = {};
  let label = "startup";
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(100)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key, ...a) => page.evaluate((k, args) => { const p = window.__kgwProbe; return p ? p[k](...args) : null; }, key, a);
  const tour = () => probe("tour");
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  const center = async (selector) => {
    await page.waitForSelector(selector, { visible: true, timeout: 10000 });
    const hit = await page.$eval(selector, (e) => {
      e.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, top = document.elementFromPoint(x, y);
      return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), top: top?.outerHTML.slice(0, 160) };
    });
    assert(hit.ok, `${label}: ${selector} center is covered by ${hit.top}`);
    return hit;
  };
  const click = async (selector) => { const p = await center(selector); await page.mouse.click(p.x, p.y); };
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  /** Every label in the tour is one line (nowrap, no taller than about one line). */
  const oneLine = async () => {
    const bad = await page.$$eval(ONE_LINE, (els) => els.filter((e) => {
      const r = e.getBoundingClientRect();
      if (!r.width || !r.height) return false;
      const cs = getComputedStyle(e), lh = parseFloat(cs.lineHeight) || parseFloat(cs.fontSize) * 1.5;
      return cs.whiteSpace !== "nowrap" || r.height > lh * 1.6 + 4;
    }).map((e) => `${e.className} (${Math.round(e.getBoundingClientRect().height)}px)`));
    assert(!bad.length, `${label}: labels that wrap: ${bad.join(", ")}`);
  };
  const focusIn = (sel) => page.evaluate((s) => !!document.activeElement?.closest(s), sel);
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  const setSize = async (s) => {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: s.width, height: s.height, deviceScaleFactor: 1, mobile: false });
    await pause(500);
  };
  const url = new URL(base);
  url.searchParams.set("kgwDemo", "1");
  url.searchParams.set("kgwTour", "1"); // the sample grove opens the tour by itself only with this opt-in
  const token = await engineToken(base);
  /** A fresh page load with this seen record (null: never seen) in the page's mirror and in the engine (the mirror
   *  first: a boot hands a mirror-only value to the engine). */
  const loadWith = async (value) => {
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await page.evaluate((k, v) => { if (v === null) localStorage.removeItem(k); else localStorage.setItem(k, v); }, TOUR_KEY, value);
    await pause(1500); // the boot's own handover to the engine is done
    const r = await fetch(new URL("/api/ui/prefs", base), {
      method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify({ key: TOUR_KEY, value }),
    });
    const j = await r.json().catch(() => null);
    assert(j?.ok, `the engine did not keep ${TOUR_KEY}: HTTP ${r.status} ${JSON.stringify(j).slice(0, 200)}`);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await clearGates();
  };
  const openWorld = async () => {
    await clearGates();
    if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
    await click("#kgWorld");
    await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
  };
  const closeWorld = async () => {
    for (let i = 0; i < 4 && (await tour())?.open; i++) { await page.keyboard.press("Escape"); await pause(300); }
    await page.keyboard.press("Escape");
    await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
    await pause(400);
  };
  const at = (i) => until(async () => { const t = await tour(); return t?.open && t.index === i ? t : null; }, `the tour did not reach picture ${i + 1}`, 5000);
  const dotOn = () => page.$eval("[data-kgw-tour-new]", (e) => !e.hidden && e.getBoundingClientRect().width > 0);
  const noBroken = async () => {
    const broken = await page.evaluate(() => {
      const i = document.querySelector(".kgw-tour-img");
      return !!i && !i.hidden && i.complete && i.naturalWidth === 0;
    });
    assert(!broken, `${label}: the tour shows a broken image`);
  };

  try {
    // ---- the served bundle carries the tour
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await clearGates();
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);
    results.bundle = bundle.url;

    // ---- 1. a new user, wide: the tour waits while a menu is open, then opens by itself over the drawn world
    label = "wide-new";
    await setSize(WIDE);
    await loadWith(null);
    await openWorld();
    let blockedCheck = "skipped: the tour opened before the View menu could";
    if (!(await tour())?.open) {
      await click("[data-kgw-viewmenu]");
      await page.waitForSelector("[data-kgw-vroot]", { visible: true, timeout: 5000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
      await pause(3500);
      assert(!(await tour()).open, `${label}: the tour opened over the open View menu`);
      await click("[data-kgw-viewmenu]");
      await until(async () => !await page.$("[data-kgw-vroot]"), "the View menu did not close");
      blockedCheck = "waited while the View menu was open";
    }
    const t0 = await until(async () => { const t = await tour(); return t?.open ? t : null; }, "the tour did not open by itself for a new user", 20000);
    assert(t0.auto, `${label}: the tour is open but not by the first-open rule`);
    assert((await probe("scene")).frames > 10, `${label}: the tour opened before the world drew`);
    assert(t0.id === "catches" && t0.index === 0 && t0.filter === "all" && !t0.offer, `${label}: the first open is not at the collage of every slide (${t0.id}, ${t0.filter})`);
    assert(t0.seen.opens === 1 && t0.seen.seen === t0.newest, `${label}: the seen record was not written (${JSON.stringify(t0.seen)})`);
    assert(!t0.dot && !await dotOn(), `${label}: the New dot is still on after the tour opened`);
    assert(await focusIn(".kgw-tour"), `${label}: focus is not inside the tour`);
    await page.waitForSelector(".kgw-tour-cap .kgw-tour-st", { visible: true });
    assert(await page.$eval(".kgw-tour-st", (e) => e.textContent) === "The ultimate catches", `${label}: the first slide is not titled The ultimate catches`);
    await pause(900);
    await shot("1-first-open");
    await audit(".kgw-tour");
    await oneLine();
    await noBroken();
    const n = t0.count;
    const visited = [0];
    const step = async (i) => { const t = await at(i); visited.push(i); return t; };
    await click(".kgw-tour [data-tour-next]");
    await step(1);
    const av0 = (await probe("scene")).avatar;
    await page.keyboard.press("ArrowRight");
    await step(2);
    await page.keyboard.press("ArrowLeft");
    await step(1);
    await pause(400);
    const av1 = (await probe("scene")).avatar;
    assert(!av1.moving && Math.hypot(av1.x - av0.x, av1.z - av0.z) < 0.05, `${label}: the arrow keys walked the avatar under the tour`);
    await click('.kgw-tour [data-tour-pips] [data-tour-go="4"]');
    await step(4);
    const far = Math.min(n - 2, 11);
    await click(`.kgw-tour [data-tour-strip] [data-tour-go="${far}"]`);
    await step(far);
    await pause(700);
    await shot("2-filmstrip-jump");
    await audit(".kgw-tour");
    await page.keyboard.press("End");
    await step(n - 1);
    assert(await page.$eval(".kgw-tour [data-tour-next]", (b) => b.disabled), `${label}: Next is not disabled at the last picture`);
    await page.keyboard.press("Home");
    const tHome = await step(0);
    const near = new Set(visited.flatMap((i) => [i - 1, i, i + 1]));
    const order = tHome.slides.map((s) => s.id);
    const early = tHome.requested.filter((id) => !near.has(order.indexOf(id)));
    assert(!early.length, `${label}: pictures far from any shown slide were loaded: ${early.join(", ")}`);
    await noBroken();
    for (let i = 0; i < 24; i++) { await page.keyboard.press("Tab"); assert(await focusIn(".kgw-tour"), `${label}: Tab left the tour`); }
    await page.keyboard.down("Shift");
    for (let i = 0; i < 6; i++) { await page.keyboard.press("Tab"); assert(await focusIn(".kgw-tour"), `${label}: Shift+Tab left the tour`); }
    await page.keyboard.up("Shift");
    await page.keyboard.press("Escape");
    await until(async () => !(await tour()).open, "Esc did not close the tour");
    assert(await page.$("#kgwView.open"), `${label}: Esc closed the world with the tour`);
    // back where it was when the tour opened by itself: the world's Close (focused as the world opened), or View when the
    // menu was opened and closed while the tour waited
    assert(await focusIn(blockedCheck.startsWith("waited") ? ".kgw-head" : "[data-kgw-close]"), `${label}: focus did not go back to where it was when the tour opened`);
    results.newUser = { blockedCheck, count: n, visited, requested: tHome.requested, seen: (await tour()).seen };

    // the Tour button (hit-tested) opens it again, at the collage, not by the rule; focus back on the button
    await click("[data-kgw-tour]");
    const t1 = await until(async () => { const t = await tour(); return t?.open ? t : null; }, "the Tour button did not open the tour");
    assert(!t1.auto && t1.index === 0 && t1.filter === "all", `${label}: the Tour button opened the tour at ${t1.id} (${t1.filter})`);
    await page.keyboard.press("Escape");
    await until(async () => !(await tour()).open, "Esc did not close the tour");
    assert(await focusIn("[data-kgw-tour]"), `${label}: focus did not go back to the Tour button`);
    // the View menu's item opens it too; focus back on View
    await click("[data-kgw-viewmenu]");
    await click("[data-kgw-vroot] [data-kgw-tour-open]");
    await until(async () => (await tour())?.open, "the View menu's item did not open the tour");
    // a closed popover fades out for 160 ms before it leaves the DOM
    await until(async () => !(await page.$("[data-kgw-vroot]")), "the View menu stayed open over the tour");
    // a picture that does not load: the quiet placeholder, never a broken image
    const victim = order.findIndex((id, i) => i > 0 && !tHome.requested.includes(id)); // never asked for: not in any cache
    if (victim > 0) {
      const path = tHome.slides[victim].image;
      const deny = (req) => { if (new URL(req.url()).pathname.endsWith(`/${path}`)) void req.respond({ status: 404, contentType: "text/plain", body: "not here" }); else void req.continue(); };
      await page.setRequestInterception(true);
      page.on("request", deny);
      try {
        await click(`.kgw-tour [data-tour-strip] [data-tour-go="${victim}"]`);
        await at(victim);
        await until(async () => (await tour()).picture === "missing", "a missing picture did not show the placeholder", 8000);
        await center(".kgw-tour-ph");
        await noBroken();
        await shot("3-placeholder");
        await audit(".kgw-tour");
        await oneLine();
      } finally {
        page.off("request", deny);
        await page.setRequestInterception(false);
      }
      results.placeholder = tHome.slides[victim].id;
    }
    await page.keyboard.press("Escape");
    await until(async () => !(await tour()).open, "Esc did not close the tour");
    assert(await focusIn("[data-kgw-viewmenu]"), `${label}: focus did not go back to View`);
    // opened again, the world does not show the tour by itself
    await closeWorld();
    await openWorld();
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
    await pause(4500);
    assert(!(await tour()).open, `${label}: the tour opened by itself a second time`);

    // ---- 2. every slide's picture and thumbnail is served, WEBP, within the budget; the manifest lists every slide
    label = "served";
    const served = await page.evaluate(async (slides) => {
      const one = async (u) => { const r = await fetch(u, { cache: "no-store" }); const b = await r.arrayBuffer(); return { u, status: r.status, type: r.headers.get("content-type") ?? "", bytes: b.byteLength }; };
      const out = [];
      for (const s of slides) out.push({ id: s.id, image: await one(s.image), thumb: await one(s.thumb) });
      const m = await fetch("assets/kgw-tour/manifest.json", { cache: "no-store" });
      return { out, manifest: m.ok ? await m.json() : null };
    }, tHome.slides);
    const bad = served.out.filter((s) => s.image.status !== 200 || s.thumb.status !== 200 || !/webp/.test(s.image.type) || !/webp/.test(s.thumb.type));
    assert(!bad.length, `pictures not served as WEBP (run capture_kgw_tour.mjs first): ${bad.map((s) => `${s.id} ${s.image.status}/${s.thumb.status} ${s.image.type}`).join(", ")}`);
    const big = served.out.filter((s) => s.image.bytes > PICTURE_MAX);
    assert(!big.length, `pictures over ${PICTURE_MAX} bytes: ${big.map((s) => `${s.id} ${s.image.bytes}`).join(", ")}`);
    const total = served.out.reduce((a, s) => a + s.image.bytes + s.thumb.bytes, 0);
    assert(total <= TOTAL_MAX, `the pictures total ${total} bytes, over ${TOTAL_MAX}`);
    assert(served.manifest, "no assets/kgw-tour/manifest.json served");
    const listed = new Set((served.manifest.slides ?? []).map((s) => s.slide));
    const unlisted = tHome.slides.filter((s) => !listed.has(s.id)).map((s) => s.id);
    assert(!unlisted.length, `manifest.json does not list ${unlisted.join(", ")}`);
    results.served = { total, pictures: served.out.map((s) => ({ id: s.id, bytes: s.image.bytes, thumb: s.thumb.bytes })), manifest: served.manifest.generated ?? null };

    // ---- 3. a returning user who saw the tour of the first Knowledge World release
    label = "wide-returning";
    const old = tHome.slides.find((s) => s.id === "catches").version;
    const expectFresh = tHome.slides.filter((s) => s.version !== old).map((s) => s.id);
    assert(expectFresh.length > 0, `${label}: every slide is from ${old}; nothing would be new`);
    await loadWith(JSON.stringify({ v: 1, seen: old, opens: 1 }));
    await openWorld();
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
    await until(dotOn, "the Tour button shows no New dot for a returning user", 10000);
    assert(await page.$eval("[data-kgw-tour]", (b) => /new pictures/i.test(b.getAttribute("aria-label") ?? "")), `${label}: the Tour button's name does not say there are new pictures`);
    await pause(4500);
    assert(!(await tour()).open, `${label}: the tour opened by itself for a returning user`);
    await shot("1-new-dot");
    await click("[data-kgw-tour]");
    const tr = await until(async () => { const t = await tour(); return t?.open ? t : null; }, "the Tour button did not open the tour");
    assert(tr.filter === "new" && tr.offer && !tr.auto, `${label}: What's new is not on (${tr.filter})`);
    assert(JSON.stringify(tr.fresh) === JSON.stringify(expectFresh), `${label}: the new slides are ${tr.fresh.join(",")}, not ${expectFresh.join(",")}`);
    assert(tr.id === expectFresh[0] && tr.index === 0 && tr.count === expectFresh.length, `${label}: it did not open at the first new slide (${tr.id})`);
    await center('.kgw-tour [data-tour-filter="new"][aria-pressed="true"]');
    await pause(900);
    await shot("2-whats-new");
    await audit(".kgw-tour");
    await oneLine();
    await noBroken();
    await click('.kgw-tour [data-tour-filter="all"]');
    const ta = await until(async () => { const t = await tour(); return t.filter === "all" ? t : null; }, "All did not show every slide");
    assert(ta.count === tHome.slides.length && ta.id === tr.id, `${label}: All shows ${ta.count} slides at ${ta.id}`);
    await click('.kgw-tour [data-tour-filter="new"]');
    await until(async () => { const t = await tour(); return t.filter === "new" && t.count === expectFresh.length ? t : null; }, "What's new did not narrow the slides again");
    await page.keyboard.press("Escape");
    await until(async () => !(await tour()).open, "Esc did not close the tour");
    const tSeen = await tour();
    assert(!await dotOn() && !tSeen.dot && tSeen.seen.seen === tSeen.newest, `${label}: the New dot or the record did not catch up (${JSON.stringify(tSeen.seen)})`);
    results.returning = { seenBefore: old, fresh: tr.fresh, seenAfter: tSeen.seen };

    // ---- 4. narrow: the Tour button, the dialog audited, the filmstrip's last thumbnail, the keys
    label = "narrow";
    await setSize(NARROW);
    await click("[data-kgw-tour]");
    const tn = await until(async () => { const t = await tour(); return t?.open ? t : null; }, "the Tour button did not open the tour");
    await pause(900);
    await shot("1-open");
    await audit(".kgw-tour");
    await oneLine();
    await click(`.kgw-tour [data-tour-strip] [data-tour-go="${tn.count - 1}"]`);
    await at(tn.count - 1);
    await page.keyboard.press("ArrowLeft");
    await at(tn.count - 2);
    await pause(700);
    await shot("2-strip-end");
    await audit(".kgw-tour");
    await noBroken();
    await page.keyboard.press("Escape");
    await until(async () => !(await tour()).open, "Esc did not close the tour");
    await closeWorld();
    results.narrow = { count: tn.count };

    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify(results, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, error: error.stack, errors, completed: results }, null, 2)).catch(() => {});
    throw new Error(`${label}: ${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
    page.off("pageerror", onError);
    page.off("console", onConsole);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
}

async function main() {
  const base = process.env.LUCID_DEMO_URL;
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL). Start the isolated start_qa_fleet.mjs engine first.");
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo resets and writes the tour's seen record. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg20(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg20")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg20.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
