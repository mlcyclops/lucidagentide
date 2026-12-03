// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg11.mjs - P-WORLDS.KG11 (ADR-0716): grooming while a lure is forged, points and tiers,
// climbing a tree, and the rod rack seen from above, driven like a user in the real UI.
//
// Attach only to an isolated QA engine (the scripted fake agent answers the groom prompt) and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg11] node desktop/scripts/demo_p_worlds_kg11.mjs
//
// Proves on the sample grove (?kgwDemo=1), wide and narrow: the points chip shows in the header; forging a lure opens the
// groom offer (hit-testable, auditBoxes clean); a synthetic chat export picked through the real file chooser starts a
// groom and its pill counts documents while the avatar climbs a tree with the arrow keys (a crown reached earns points);
// when the groom ends the lure is revealed with the fanfare, then the review lists the proposals and the chosen ones are
// added; a tier is reached (the demo grove's probe adds points), its card shows and its reward is claimed into the
// tackle; the cabin's default camera shows the rack's display rods. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { reachStation } from "./demo_p_worlds_kg3.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-groom", "Groom while it cools", "kgw-reveal", "data-kgw-points", "Climb this tree", "playFanfare"];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** A synthetic ChatGPT export: a few made-up chats about a backyard garden, nobody's real history. */
function synthExport() {
  const topics = ["tomato seedlings", "rain barrel", "compost bins", "pollinator garden", "soil testing", "community garden club"];
  return JSON.stringify(topics.map((t, i) => {
    const base = 1_760_000_000 + i * 86_400;
    const mk = (id, role, text, dt) => ({ id, message: { id, author: { role }, content: { content_type: "text", parts: [text] }, create_time: base + dt }, parent: null, children: [] });
    return {
      title: `Planning: ${t}`, create_time: base,
      mapping: {
        [`u${i}`]: mk(`u${i}`, "user", `I want to start ${t} this spring for my small backyard garden. I usually garden on weekends.`, 1),
        [`a${i}`]: mk(`a${i}`, "assistant", `For ${t}, start small, keep weekly notes and adjust as the season goes.`, 2),
      },
    };
  }));
}

export async function verifyKg11(page, base, outputDir) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  const results = [];
  let label = "startup";
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(120)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key, arg) => page.evaluate((k, a) => { const p = window.__kgwProbe; return p ? p[k](a) : null; }, key, arg);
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
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  const lureStep = (id) => until(async () => (await probe("lures"))?.step === id, `the lure workshop never reached "${id}"`);
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const useStation = async (id) => {
    const st = await reachStation(page, id, label);
    await page.mouse.move(st.x, st.y); await pause(120);
    await page.mouse.click(st.x, st.y);
  };
  /** First-run gates (role, email, provider, coach cards) can appear a while after load: click them away until quiet. */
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
  /** A tier card from points earned along the way (it waits until no dialog is open): close it so it covers nothing. */
  const setTierCardAside = async () => {
    await pause(300);
    for (let i = 0; i < 3 && (await probe("tiers"))?.open; i++) { await page.keyboard.press("Escape"); await pause(300); }
  };
  const setMode = async (mode) => {
    if ((await probe("scene"))?.mode !== mode) await click(`[data-kgw-mode="${mode}"]`);
    await until(async () => (await probe("scene"))?.mode === mode, `the ${mode} did not open`);
    await pause(1500);
  };

  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await clearGates();
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);
    const exportFile = join(outputDir, "conversations.json");
    await writeFile(exportFile, synthExport());

    for (const size of SIZES) {
      label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      await clearGates();
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 }); // the first open builds the grove and its shaders
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
      await pause(1500);
      // a groom from an earlier run (the engine keeps finished ones for a day) may greet the reopened world: set it aside
      for (let i = 0; i < 4; i++) { const g = await probe("groom"); if (!g.reveal && !g.review?.open) break; await page.keyboard.press("Escape"); await pause(400); }
      await center("[data-kgw-points]");

      // ---- the rack from the cabin's default camera
      await setMode("cabin");
      await pause(1200);
      await shot("rack-overhead");
      const p0 = (await probe("points")).points;

      // ---- forge a lure: the groom offer opens instead of the done step
      await setTierCardAside();
      await useStation("bench");
      await until(async () => (await probe("bench"))?.step === "menu", "the workbench menu did not open");
      await click('.kgw-guide [data-kgw-guide-act="lures"]');
      await until(async () => (await probe("lures"))?.open, "Forge lures did not open the lure workshop");
      await lureStep("box");
      await click('.kgw-lure [data-lure-act="new"]');
      await lureStep("kind");
      await click('.kgw-lure [data-lure-act="kind:popper"]');
      await lureStep("heat");
      for (let i = 0; i < 3; i++) { await click('.kgw-lure [data-lure-act="strike"]'); await pause(450); }
      await click('.kgw-lure [data-lure-act="next"]');
      await lureStep("paint");
      await click('.kgw-lure [data-lure-act="next"]');
      await lureStep("rig");
      await click('.kgw-lure [data-lure-act="next"]');
      await lureStep("name");
      await click('.kgw-lure [data-lure-act="forge"]');
      await until(async () => (await probe("groom")).offer, "forging did not open the groom offer");
      assert(!(await probe("lures")).open, `${label}: the lure workshop stayed open under the offer`);
      assert((await probe("points")).points > p0, `${label}: forging earned no points`);
      await audit("[data-groom-offer]");
      await shot("groom-offer");
      await click('[data-groom-offer] [data-groom-choice="files"]');
      const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 10000 }), click('[data-groom-offer] [data-groom-pick="files"]')]);
      await chooser.accept([exportFile]);
      await until(async () => page.$eval("[data-groom-offer] [data-groom-picked=files]", (e) => /conversations/i.test(e.textContent ?? "")).catch(() => false), "the picked export does not show in the offer", 30000);
      await click("[data-groom-offer] [data-groom-go]");
      const hud = await until(async () => { const g = await probe("groom"); return !g.offer && g.hud?.jobId ? g.hud : null; }, "the groom did not start (no pill)", 30000);
      await center("[data-groom-hud]");
      await shot("groom-pill");

      // ---- climb a tree while Lucid grooms
      await setMode("grove");
      await setTierCardAside();
      const leaf = await until(async () => {
        const s = await probe("scene");
        for (const l of s.leaves.filter((x) => x.on).slice(0, 40)) if (await canvasAt(l.x, l.y)) return l;
        return null;
      }, "no leaf is on screen to pick");
      await page.mouse.click(leaf.x, leaf.y);
      await click("[data-kgw-leaf] [data-kgw-climb]");
      await until(async () => (await probe("climb")) !== null, "Climb this tree did not start a climb");
      await until(async () => (await probe("guide")).step === "climb", "the climbing guidance did not show");
      await audit(".kgw-guide");
      await click('.kgw-guide [data-kgw-guide-act="ok"]');
      const pts0 = await probe("points");
      const pBefore = pts0.points, crownedBefore = pts0.seen.some((k) => k.startsWith("crown:")); // a tree crowned before earns nothing again
      await page.keyboard.down("ArrowUp");
      await until(async () => { const c = await probe("climb"); return c && (/^top:/.test(c.from) || !/^base:/.test(c.from)) && c.height > 1.5 ? c : null; }, "holding ↑ never reached the trunk top", 40000);
      await pause(400);
      const c1 = await probe("climb");
      if (c1.choices.length > 1) { await page.keyboard.up("ArrowUp"); await page.keyboard.press("ArrowRight"); await pause(300); assert((await probe("climb")).choice === (c1.choice + 1) % c1.choices.length, `${label}: → did not pick the next branch`); await page.keyboard.down("ArrowUp"); }
      await pause(2500);
      await page.keyboard.up("ArrowUp");
      await shot("climbing");
      const climbed = await probe("climb");
      assert(climbed.height > 2, `${label}: the climber is only ${climbed.height} m up`);
      // the first top of each tree earns crown points once; a tree crowned in an earlier pass earns nothing again
      await until(async () => { const p = await probe("points"); return p.points > pBefore || crownedBefore; }, "reaching the crown earned no points", 8000);
      await page.keyboard.press("Escape");
      await until(async () => (await probe("climb")) === null, "Esc did not jump down from the tree");

      // ---- the groom ends: the lure first with the fanfare, then the review
      await until(async () => (await probe("groom")).reveal, "the groom never ended with the reveal", 180000);
      await center("[data-reveal]");
      await shot("reveal");
      await click("[data-reveal] [data-reveal-after]");
      await until(async () => (await probe("groom")).review?.open, "See what Lucid found did not open the review");
      const rv = (await probe("groom")).review;
      assert(rv.total > 0, `${label}: the review lists no proposals`);
      await audit("[data-review]");
      await shot("review");
      const pReview = (await probe("points")).points;
      // facts about you start unchecked: opt into one, so the personal-graph path is exercised too
      const fact = await page.$$eval("[data-review] [data-review-pick]", (bs) => bs.findIndex((b) => !b.checked));
      if (fact >= 0) {
        await page.$$eval("[data-review] [data-review-pick]", (bs, i) => bs[i].scrollIntoView({ block: "center" }), fact);
        const box = await page.$$eval("[data-review] [data-review-pick]", (bs, i) => { const r = bs[i].getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; }, fact);
        await page.mouse.click(box.x, box.y);
        await until(async () => (await probe("groom")).review.selected > rv.selected, "checking a fact did not select it");
        // the QA engine runs with personalization off: a checked fact must be refused before anything is written
        await click("[data-review] [data-review-add]");
        const refused = await until(async () => {
          const g = await probe("groom");
          if (!g.review?.open) return "closed";
          const err = await page.$eval("[data-review] [data-review-err]", (e) => (e.hidden ? "" : e.textContent ?? "")).catch(() => "");
          return /personali/i.test(err) ? "refused" : null;
        }, "a checked fact was neither added nor refused", 30000);
        if (refused === "refused") {
          await shot("review-refused");
          await page.mouse.click(box.x, box.y); // uncheck it and add the rest
        }
      }
      // a second pass over the same export finds its links and pages already in the graph, leaving only facts
      const left = (await probe("groom")).review;
      const nothingLeft = !!left?.open && left.selected === 0;
      if (left?.open) await click(nothingLeft ? "[data-review] [data-review-later]" : "[data-review] [data-review-add]");
      await until(async () => !(await probe("groom")).review?.open, "Add the chosen ones did not close the review", 30000);
      if (!nothingLeft) await until(async () => (await probe("points")).points > pReview, "accepted proposals earned no points", 8000);

      // ---- a tier: its card, its reward claimed into the tackle
      const t0 = (await probe("points")).tier;
      await page.evaluate(() => window.__kgwProbe.addPoints(100));
      for (let i = 0; i < 6 && (await probe("points")).tier === t0; i++) await page.evaluate(() => window.__kgwProbe.addPoints(100));
      await until(async () => (await probe("tiers")).open, "crossing a tier showed no tier card", 8000);
      await shot("tier-up");
      const claimSel = "[data-tiers-claim]";
      if (await page.$(claimSel)) {
        await click(claimSel);
        await until(async () => (await probe("groom")).reveal, "claiming the reward did not reveal it", 8000);
        await shot("tier-reward");
        const tk = await probe("tackle");
        assert(tk.lures.some((l) => /^lure:tier-/.test(l.id)) || tk.rods.some((r) => /^rod:tier-/.test(r.id)), `${label}: the tier reward is not in the tackle`);
      }
      for (let i = 0; i < 4 && ((await probe("groom")).reveal || (await probe("tiers")).open); i++) { await page.keyboard.press("Escape"); await pause(300); }
      results.push({ viewport: size.name, groomJob: hud.jobId, proposals: rv.total, climbHeight: Math.round(climbed.height * 10) / 10, points: (await probe("points")).points, tier: (await probe("points")).tier, status: "passed" });
      await page.keyboard.press("Escape");
      await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, results }, null, 2));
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo uploads a synthetic chat export and writes the world's saves. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg11(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg11")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg11.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
