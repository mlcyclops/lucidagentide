// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg4.mjs - P-WORLDS.KG4 (ADR-0710): crafting new ideas at the Knowledge World's
// crafting table, driven like a user in the real UI.
//
// Attach only to an isolated QA engine (its fake omp answers the draft and refine side calls with
// desktop/scripts/fleet_demo/scripts/11_kgw_draft.json and 12_kgw_refine.json) and a browser with a disposable profile.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg4] node desktop/scripts/demo_p_worlds_kg4.mjs
//
// Proves on the sample grove (?kgwDemo=1):
//   wide, the review path: at the crafting table the user types a goal, unticks the pre-checked auto-add box, picks
//   "Just my idea", makes a new graph, gets a draft (5 ideas, 3 questions), answers a question (the refine adds an
//   idea), opens the draft window (hit-testable, auditBoxes clean, inset about 12.5% a side), and adds the ideas.
//   narrow, the auto path: the box stays ticked, the ideas land straight away.
// Both: the guide says they were added, the world switches to that graph, the new leaves grow in (the probe's
// sprout count), a reward lands in the chest and its card shows. No page error, no shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";
import { reachStation } from "./demo_p_worlds_kg3.mjs";

const RUNS = [
  { name: "wide", width: 1600, height: 1000, auto: false, graph: "Reef ideas" },
  { name: "narrow", width: 1100, height: 800, auto: true, graph: "Reef ideas narrow" },
];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-draft", "data-draft-commit", "playChime", "sprout", "Just my idea"];
const GOAL = "How coral reefs bounce back after a hot summer";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg4(page, base, outputDir) {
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
    for (const deadline = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key) => page.evaluate((k) => { const p = window.__kgwProbe; return p ? p[k]() : null; }, key);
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
  const step = async (id, ms = 30000) => until(async () => { const c = await probe("craft"); if (c?.error) throw new Error(`${label}: the crafting flow failed: ${c.error}`); return c?.step === id ? c : null; }, `the crafting guide never reached "${id}" (at ${JSON.stringify((await probe("craft"))?.step)})`, ms);
  const type = async (selector, text) => { await click(selector); await page.keyboard.down("Control"); await page.keyboard.press("a"); await page.keyboard.up("Control"); await page.keyboard.type(text); };
  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);

    for (const run of RUNS) {
      label = run.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: run.width, height: run.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 10000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames");
      await click('[data-kgw-mode="cabin"]');
      await until(async () => (await probe("scene"))?.mode === "cabin", "the Cabin did not open");
      await pause(1500);

      // walk to the crafting table and start
      const st = await reachStation(page, "craft", label);
      await page.mouse.move(st.x, st.y);
      await pause(150);
      await page.mouse.click(st.x, st.y);
      let c = await step("goal", 15000);
      // pre-checked on a fresh page; after that the flow keeps what the user chose (the wide run unticks it)
      if (run === RUNS[0]) assert(c.auto === true, `${label}: the auto-add box is not pre-checked`);
      if (c.target?.kgName !== run.graph) {
        // Change graph: this run's own graph, made new the first time
        await click(".kgw-guide [data-kgw-guide-act=graph]");
        await step("target");
        const named = await page.$$eval(".kgw-guide [data-kgw-guide-act]", (bs, n) => bs.find((b) => b.textContent.trim() === n)?.dataset.kgwGuideAct ?? null, run.graph);
        if (named) await click(`.kgw-guide [data-kgw-guide-act="${named}"]`);
        else {
          await click(".kgw-guide [data-kgw-guide-act=new]");
          await step("new");
          await type(".kgw-guide [data-kgw-guide-in=name]", run.graph);
          await click(".kgw-guide [data-kgw-guide-act=create]");
        }
        c = await step("goal");
        assert(c.target?.kgName === run.graph, `${label}: the target is ${JSON.stringify(c.target)} after picking ${run.graph}`);
      }
      const boxLabel = await page.$eval(".kgw-guide .kgw-guide-check span", (e) => e.textContent);
      assert(boxLabel.includes(run.graph), `${label}: the auto-add box does not name the target graph: ${JSON.stringify(boxLabel)}`);
      await type(".kgw-guide [data-kgw-guide-in=goal]", GOAL);
      const ticked = () => page.$eval(".kgw-guide [data-kgw-guide-check=auto]", (e) => e.checked);
      if (await ticked() !== run.auto) {
        await click(".kgw-guide [data-kgw-guide-check=auto]");
        await until(async () => await ticked() === run.auto, `the auto-add box did not ${run.auto ? "tick" : "untick"}`);
      }
      await click(".kgw-guide [data-kgw-guide-act=idea]");
      const before = (await probe("scene")).sprout.total;
      let added;
      if (!run.auto) {
        c = await step("ready");
        assert(c.draft?.pages === 5 && c.draft.questions === 3, `${label}: the draft is ${JSON.stringify(c.draft)}, not 5 ideas and 3 questions`);
        assert(c.target?.kgName === run.graph, `${label}: the draft targets ${JSON.stringify(c.target)}`);
        await audit(".kgw-guide");
        await page.screenshot({ path: join(outputDir, `${label}-ready.png`) });
        // answer the first question: the refine adds an idea
        await click('.kgw-guide [data-kgw-guide-chip="0"]');
        await step("answer");
        await type(".kgw-guide [data-kgw-guide-in=answer]", "Yes, and add the fish that keep the reef clean.");
        await click(".kgw-guide [data-kgw-guide-act=refine]");
        c = await step("ready");
        assert(c.draft?.pages === 6, `${label}: the refined draft has ${c.draft?.pages} ideas, not 6`);
        // the draft window: a flat graph of the new ideas, inset about 12.5% a side
        await click(".kgw-guide [data-kgw-guide-act=open]");
        await until(async () => (await probe("craft"))?.popup, "the draft window did not open");
        await page.waitForSelector(".kgw-draft .kg-node.draft", { visible: true, timeout: 10000 });
        await pause(900);
        const box = await page.$eval(".kgw-draft", (e) => { const r = e.getBoundingClientRect(), s = e.parentElement.getBoundingClientRect(); return { l: (r.left - s.left) / s.width, r: (s.right - r.right) / s.width, t: (r.top - s.top) / s.height, b: (s.bottom - r.bottom) / s.height }; });
        assert(Object.values(box).every((v) => v > 0.06 && v < 0.2), `${label}: the draft window inset is ${JSON.stringify(box)}, not about 12.5% a side`);
        const nodes = await page.$$eval(".kgw-draft .kg-node.draft", (n) => n.length);
        assert(nodes === 6, `${label}: the draft window shows ${nodes} new ideas, not 6`);
        await center(".kgw-draft [data-draft-commit]");
        await audit(".kgw-draft");
        await page.screenshot({ path: join(outputDir, `${label}-draft.png`) });
        await click(".kgw-draft [data-draft-commit]");
        added = 6;
      } else {
        added = 5;
      }
      c = await step("done", 30000);
      await until(async () => (await probe("scene")).mode === "grove", "the world did not go out to the grove");
      const grown = await until(async () => { const s = (await probe("scene")).sprout; return s.total >= before + added ? s : null; }, `the new leaves did not grow in (sprout ${JSON.stringify((await probe("scene")).sprout)})`, 15000);
      await pause(1100);
      await page.screenshot({ path: join(outputDir, `${label}-bloom.png`) });
      const g = await probe("graph");
      assert(g.nodes >= added, `${label}: the world shows ${g.nodes} nodes after adding ${added}`);
      await until(async () => page.$eval("[data-kgw-found]", (e) => !e.hidden).catch(() => false), "no reward card after the commit", 8000);
      await page.screenshot({ path: join(outputDir, `${label}-reward.png`) });
      results.push({ viewport: run.name, path: run.auto ? "auto" : "review", graph: run.graph, added, sprout: grown, nodes: g.nodes, status: "passed" });
      // close the reward card, the guide and the world
      for (let i = 0; i < 4 && await page.$("#kgwView.open"); i++) { await page.keyboard.press("Escape"); await pause(250); }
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo writes to the engine's knowledge base. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    const outputDir = resolve(process.env.LUCID_DEMO_OUTPUT_DIR ?? "out/demo-p-worlds-kg4");
    const results = await verifyKg4(page, base, outputDir);
    console.log(JSON.stringify({ ok: true, results }, null, 2));
  } finally {
    await page.close().catch(() => {});
    await browser.disconnect();
  }
}

if (process.argv[1]?.endsWith("demo_p_worlds_kg4.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
