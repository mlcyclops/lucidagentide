// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_policy_7.mjs
//
// P-POLICY.7 (ADR-0857): real-browser proof of the website card for a site on the local network. It boots a QA
// engine (start_qa_fleet.mjs, temp home) whose stand-in agent opens one page, and its own headless Chromium with a
// temp profile. The page's name is on the user's whitelist, Allow all is off, and the name resolves to a private
// address (nip.io answers 10.1.2.3 for it, so the run needs DNS). With real mouse input, at a wide and a narrow window,
// in Lucid Dark and Lucid Light:
//   1. the card shows the address and the sentence "<name> is at 10.1.2.3 on your local network"; the sentence and the
//      buttons are on top, the text stays inside, and the card passes the spacing audit (auditBoxes, ADR-0633);
//   2. "Allow once" lets the page open and stores nothing.
//   3. Visualize: the badge on Main opens the ask; it shows the address and the same sentence, Auto is the card's
//      "Always allow this site", the buttons are on top, the spacing audit passes, and Approve lets the page open.
// Then once: "Allow this site" keeps `localAddress` on the whitelist entry, and the next open shows no card.
//
// Run (build the renderer first): cd desktop && bun run build-renderer && cd .. && node desktop/scripts/demo_p_policy_7.mjs
// Env: LUCID_DEMO_BROWSER (browser executable), LUCID_DEMO_PORT (7847), LUCID_DEMO_SHOTS=<folder> saves stills.

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const PORT = Number(process.env.LUCID_DEMO_PORT ?? 7847);
const URL_ = `http://127.0.0.1:${PORT}/`;
const SHOTS = process.env.LUCID_DEMO_SHOTS;
const SIZES = [{ name: "wide", width: 1440, height: 900 }, { name: "narrow", width: 940, height: 640 }];
const THEMES = ["lucid-dark", "lucid-light"];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";
// A long name: the sentence must wrap inside the card.
const HOST = "release-notes-and-build-artifacts-for-the-platform-team.git.10.1.2.3.nip.io";
const PAGE = `https://${HOST}/team/handbook`;
const QUESTION = `${HOST} is at 10.1.2.3 on your local network`;
const CARD = '#egressDock .perm-egress[data-streaming="1"]';
const SCRIPT = {
  id: "local-site", title: "Open a page on the local network", prompt: "open the team handbook", keywords: ["open the team handbook"], default: true,
  steps: [
    { type: "say", text: "Opening the team handbook." },
    { type: "ask", command: "open", url: PAGE, output: "Opened the handbook.", deny: [{ type: "say", text: "The page was not opened." }] },
    { type: "say", text: "Done." },
  ],
};

// The same page after a short wait: time to open Visualize, which covers the prompt bar, before the agent asks.
const LATER = "read the team handbook later";
const SCRIPT_LATER = { ...SCRIPT, id: "local-site-later", title: "Open a page on the local network after a wait", prompt: LATER, keywords: [LATER], default: false, steps: [SCRIPT.steps[0], { type: "pause", ms: 3000 }, ...SCRIPT.steps.slice(1)] };

const assert = (ok, message) => { if (!ok) throw new Error(message); };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(read, what, ms = 20_000) {
  for (const end = Date.now() + ms; ; await pause(100)) {
    const v = await read();
    if (v) return v;
    assert(Date.now() < end, what);
  }
}

async function bootEngine() {
  const scripts = mkdtempSync(join(tmpdir(), "lucid-demo-policy7-scripts-"));
  writeFileSync(join(scripts, "local_site.json"), JSON.stringify(SCRIPT));
  writeFileSync(join(scripts, "local_site_later.json"), JSON.stringify(SCRIPT_LATER));
  const child = spawn("bun", [join(HERE, "fleet_demo", "start_qa_fleet.mjs"), String(PORT)], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, QA_SCRIPT_DIR: scripts } });
  let log = "";
  for (const s of [child.stdout, child.stderr]) s.on("data", (d) => { log += d; });
  await until(() => { assert(child.exitCode === null, `the QA engine exited:\n${log}`); return /QA fleet engine ready/.test(log); }, "the QA engine did not start", 150_000);
  const { root } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${PORT}`, "fleet.json"), "utf8"));
  return { child, scripts, omp: join(root, "home", ".omp") };
}

export async function verifyPolicy7(page, omp) {
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const whitelist = join(omp, "lucid-whitelist.json");
  const entry = { id: "handbook", kind: "domain", pattern: HOST, zone: "internal", scope: "always" };
  const shot = async (name) => { if (SHOTS) await page.screenshot({ path: join(SHOTS, `policy7-${name}.png`) }); };
  const passGates = async () => {
    for (let quiet = 0; quiet < 3; await pause(250)) {
      const hit = await page.evaluate((sel) => { const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0); b?.click(); return !!b; }, GATES);
      quiet = hit ? 0 : quiet + 1;
    }
  };
  const click = async (sel, what) => {
    const c = await until(() => page.evaluate((s) => {
      const e = document.querySelector(s);
      if (!e?.getClientRects().length) return null;
      e.scrollIntoView({ block: "nearest" });
      const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
      return { x, y, onTop: e.contains(document.elementFromPoint(x, y)) };
    }, sel), `${what} is not shown`);
    assert(c.onTop, `${what} is covered`);
    await page.mouse.click(c.x, c.y);
  };
  // The stand-in agent asks once per session (later asks run as allowed), so each open starts a new session.
  const load = async () => {
    await page.evaluate(async () => {
      const token = document.querySelector('meta[name="lucid-token"]').content;
      await fetch("/api/newSession", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: "{}" });
    });
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 30_000 });
    await passGates();
  };
  const send = async (text = "open the team handbook") => {
    await click("#input", "the prompt bar");
    await page.keyboard.type(text);
    await page.keyboard.press("Enter");
  };
  const turnEnds = (what) => until(() => page.evaluate(() => !document.querySelector("#thread .cursor") && !document.querySelector('.perm[data-streaming="1"]')), `${what}: the turn did not end`, 30_000);

  for (const size of SIZES) {
    await page.setViewport({ width: size.width, height: size.height });
    for (const theme of THEMES) {
      const id = `${size.name}-${theme}`;
      writeFileSync(whitelist, JSON.stringify({ version: 1, entries: [entry], posture: { allowAll: false, allowWebSearch: true } }));
      await page.evaluate(async (t) => {
        localStorage.setItem("lucid.theme", t);
        const token = document.querySelector('meta[name="lucid-token"]').content;
        await fetch("/api/settings", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify({ theme: t }) });
      }, theme);
      await load();
      await until(() => page.evaluate((t) => document.documentElement.dataset.theme === t, theme), `${id}: the theme did not apply`);
      await send();
      await until(() => page.evaluate((s) => !!document.querySelector(s)?.getClientRects().length, CARD), `${id}: no website card is shown`, 30_000)
        .catch(async (e) => { await shot(`${id}-no-card`); throw e; });
      await pause(400);
      const look = await page.$eval(CARD, (e) => {
        e.scrollIntoView({ block: "nearest" });
        e.id = "demoPolicy7Card";
        const r = e.getBoundingClientRect();
        const why = e.querySelector(".perm-exec-why");
        const w = why?.getBoundingClientRect();
        return {
          url: e.querySelector(".perm-url")?.textContent ?? "",
          why: why?.textContent ?? null,
          whyOnTop: !!w && why.contains(document.elementFromPoint(w.left + w.width / 2, w.top + w.height / 2)),
          inside: [...e.querySelectorAll("span, code, b, button, div")].every((x) => [...x.getClientRects()].every((q) => q.width === 0 || (q.left >= r.left - 1 && q.right <= r.right + 1))),
          wide: e.scrollWidth > e.clientWidth + 1,
          color: why ? getComputedStyle(why).color : "", bg: why ? getComputedStyle(why).backgroundColor : "",
        };
      });
      assert(look.url === PAGE, `${id}: the card shows ${look.url}`);
      assert(look.why === QUESTION, `${id}: the sentence is ${JSON.stringify(look.why)}`);
      assert(look.whyOnTop, `${id}: the sentence is covered`);
      assert(look.inside && !look.wide, `${id}: text leaves the card`);
      assert(look.color !== look.bg, `${id}: the sentence has the color of its background`);
      const spacing = await page.evaluate(auditBoxes, "#demoPolicy7Card", MIN_GAP);
      assert(!spacing.length, `${id}: spacing: ${spacing.slice(0, 4).join("; ")}`);
      await shot(id);
      await click(`${CARD} [data-oid="egress:allow-once"]`, `${id}: Allow once`);
      await turnEnds(id);
      const stored = JSON.parse(readFileSync(whitelist, "utf8")).entries;
      assert(!stored.some((e) => e.localAddress), `${id}: Allow once stored the answer`);
      await page.evaluate(() => document.getElementById("demoPolicy7Card")?.removeAttribute("id"));
      console.log(`  ok ${id}`);
    }
    // Visualize (open before the agent asks: it hears Main's asks while it is open) shows the same question.
    const ASK = "#vizView [data-viz-ask]";
    await load();
    await send(LATER);
    await page.evaluate(() => { document.querySelector("#fleetDock [data-dock-min]")?.click(); document.getElementById("ctViz")?.click(); });
    await page.waitForSelector("#vizView [data-viz-stage]", { visible: true, timeout: 8000 });
    await click('#vizView [data-viz-view="2d"]', `${size.name}: the 2D switch`); // headless Chromium may have no WebGL for the 3D view
    await until(() => page.evaluate(() => !!document.querySelector('#vizView [data-viz-ask-badge="main"]')?.getClientRects().length), `${size.name}: no badge on Main`, 30_000)
      .catch(async (e) => { await shot(`${size.name}-no-badge`); throw e; });
    await page.evaluate(() => document.querySelectorAll(".toast").forEach((t) => t.remove()));
    await click('#vizView [data-viz-ask-badge="main"]', `${size.name}: the badge on Main`);
    await until(() => page.evaluate((s) => !!document.querySelector(s)?.getClientRects().length, ASK), `${size.name}: Visualize did not open the ask`);
    await pause(300);
    const viz = await page.$eval(ASK, (e) => {
      const r = e.getBoundingClientRect();
      const why = e.querySelector("[data-viz-ask-why]");
      const w = why?.getBoundingClientRect();
      const top = (x) => { const q = x.getBoundingClientRect(); return x.contains(document.elementFromPoint(q.left + q.width / 2, q.top + q.height / 2)); };
      return {
        sum: e.querySelector("[data-viz-ask-sum]")?.textContent ?? "",
        why: why && !why.hidden ? why.textContent : null,
        whyOnTop: !!w && w.height > 0 && top(why),
        buttons: [...e.querySelectorAll("[data-viz-ask-act]")].every((b) => !b.hidden && top(b)),
        auto: e.querySelector("[data-viz-ask-act=auto]")?.getAttribute("aria-label") ?? "",
        inside: [...e.querySelectorAll("p, span, b, button")].every((x) => [...x.getClientRects()].every((q) => q.width === 0 || (q.left >= r.left - 1 && q.right <= r.right + 1))),
        onScreen: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
      };
    });
    await shot(`${size.name}-visualize`);
    assert(viz.sum === PAGE, `${size.name}: Visualize shows ${viz.sum}`);
    assert(viz.why === QUESTION, `${size.name}: Visualize's sentence is ${JSON.stringify(viz.why)}`);
    assert(viz.whyOnTop && viz.buttons, `${size.name}: Visualize's sentence or a button is covered`);
    assert(viz.auto === "Auto: Always allow this site", `${size.name}: Visualize's Auto is ${JSON.stringify(viz.auto)}`);
    assert(viz.inside && viz.onScreen, `${size.name}: Visualize's ask leaves its card or the window`);
    const vizSpacing = await page.evaluate(auditBoxes, ASK, MIN_GAP);
    assert(!vizSpacing.length, `${size.name}: Visualize spacing: ${vizSpacing.slice(0, 4).join("; ")}`);
    await click(`${ASK} [data-viz-ask-act="once"]`, `${size.name}: Visualize's Approve`);
    await turnEnds(`${size.name}-visualize`);
    assert(!JSON.parse(readFileSync(whitelist, "utf8")).entries.some((e) => e.localAddress), `${size.name}: Visualize's Approve stored the answer`);
    await page.evaluate(() => document.getElementById("ctViz")?.click());
    console.log(`  ok ${size.name} Visualize`);
  }

  // "Allow this site" is kept on the entry; the next open of the page asks nothing.
  await load();
  await send();
  await until(() => page.evaluate((s) => !!document.querySelector(s)?.getClientRects().length, CARD), "no website card is shown", 30_000);
  await click(`${CARD} [data-oid="egress:allow-site"]`, "Allow this site");
  await turnEnds("allow this site");
  const kept = JSON.parse(readFileSync(whitelist, "utf8")).entries.find((e) => e.id === "handbook");
  assert(kept?.localAddress === true, `the entry was not marked: ${JSON.stringify(kept)}`);
  await load();
  await send();
  await until(() => page.evaluate(() => document.body.innerText.includes("Opened the handbook.") || document.body.innerText.includes("Done.")), "the remembered site did not open", 30_000);
  await pause(4000);
  await turnEnds("the remembered site");
  assert(!(await page.$(CARD)), "the remembered site still asks");
  console.log("  ok Allow this site is kept on the entry and the site no longer asks");
  assert(!errors.length, `page errors: ${errors.join(" | ")}`);
}

if (process.argv[1]?.endsWith("demo_p_policy_7.mjs")) {
  const exe = [process.env.LUCID_DEMO_BROWSER, "/usr/lib/chromium/chromium", "/usr/bin/chromium", "/Applications/Chromium.app/Contents/MacOS/Chromium"].find((p) => p && existsSync(p));
  assert(exe, "Set LUCID_DEMO_BROWSER to a Chromium executable.");
  if (SHOTS) mkdirSync(SHOTS, { recursive: true });
  const profile = mkdtempSync(join(tmpdir(), "lucid-demo-policy7-"));
  let engine, browser;
  try {
    engine = await bootEngine();
    const js = await (await fetch(URL_ + "app.js")).text();
    assert(js.includes("wlProblems") && js.includes("data-viz-ask-why"), "the served /app.js is not this build: run build-renderer");
    console.log("  ok served bytes");
    browser = await puppeteer.launch({ executablePath: exe, headless: true, userDataDir: profile, args: ["--no-first-run", "--enable-unsafe-swiftshader", "--use-angle=swiftshader"] }); // Visualize draws with WebGL
    const page = await browser.newPage();
    await page.goto(URL_, { waitUntil: "domcontentloaded" });
    await verifyPolicy7(page, engine.omp);
    console.log("P-POLICY.7 passed.");
  } catch (e) {
    console.error(`P-POLICY.7 FAILED: ${e?.stack ?? e}`);
    process.exitCode = 1;
  } finally {
    await browser?.close().catch(() => {});
    if (engine) { const gone = new Promise((r) => engine.child.once("exit", r)); engine.child.kill("SIGTERM"); await gone; rmSync(engine.scripts, { recursive: true, force: true }); }
    rmSync(profile, { recursive: true, force: true });
  }
}
