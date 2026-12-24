// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_asksage_key_1.mjs
//
// P-ASKSAGE-KEY.1: real-browser proof that the AskSage key and the address it is for are one save, in the first-run
// "Set up CUI mode" dialog and on the AskSage card in Settings. Three local servers stand in for AskSage and note
// which key each of them is sent. With real mouse and keyboard input this script proves that:
//   1. opening the dialog saves nothing; "Save & turn on Lockdown" sends the key and the address in ONE request,
//      and the first address then gets that key;
//   2. "Save URL" with a new address and no key removes the stored key, says so, and the new address never gets
//      the old key;
//   3. "Save URL" with a new address and a key typed into the key field stores both, and that address gets only
//      its own key;
//   4. every control used is the topmost element at its own center (document.elementFromPoint) in a wide and a
//      narrow window, and auditBoxes (P-SPACING.1) finds nothing on the dialog or the card;
//   5. the served /app.js carries the new code.
//
// Run alone it starts an isolated QA engine (desktop/scripts/fleet_demo/start_qa_fleet.mjs, temp HOME) and a
// browser with a fresh temp profile, and stops both in `finally`. On Linux the QA engine gets a `secret-tool` of
// its own that keeps the vault's master key in the demo's temp folder, so no real keyring is touched.
//   node desktop/scripts/demo_p_asksage_key_1.mjs
//   LUCID_DEMO_REPO=<baseline checkout> node desktop/scripts/demo_p_asksage_key_1.mjs   (expected to fail)
// Env: LUCID_DEMO_BROWSER (browser executable), LUCID_DEMO_BROWSER_ARGS (more arguments for it, separated by blanks),
// LUCID_DEMO_PORT (7841), LUCID_DEMO_CDP_PORT (9351), LUCID_DEMO_OUT (a folder for pictures of the page: at each
// step, and when a check fails), LUCID_DEMO_THEME (a theme id such as lucid-light; without it the engine's default).
// Attach mode: LUCID_DEMO_URL=http://127.0.0.1:<port>/ plus LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> (or
// LUCID_DEMO_CDP_URL=ws://...) of a QA engine that has never been set up and a usable key vault; never a user session.

import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const SKIP_GATES = "#roleGateSkip, #emailGateSkip, #provChoice [data-prov=later], .coach-card [data-coach-skip], .dod [data-ok]";
const KEY = { a: "qa-asksage-key-AAAA-0001", c: "qa-asksage-key-CCCC-0003" };
const SIZES = [[1440, 900], [940, 600]];

/** Local stand-ins for AskSage under /a, /b and /c: which keys each was sent. */
async function startGateways() {
  const seen = { a: new Set(), b: new Set(), c: new Set() };
  const server = createServer((req, res) => {
    const which = req.url?.split("/")[1];
    const key = String(req.headers["x-access-tokens"] ?? "");
    if (seen[which] && key) seen[which].add(key);
    req.resume();
    res.writeHead(200, { "content-type": "application/json" });
    res.end("{}");
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const base = (which) => `http://127.0.0.1:${server.address().port}/${which}/server`;
  return { seen, base, stop: () => server.close() };
}

export async function verifyAsksageKey(page, url, gateways, shot = async () => {}) {
  const results = {};
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(url)).text())?.[1] ?? "";
  assert(token, `no lucid-token in ${url}`);
  const stored = async () => (await (await fetch(new URL("api/asksage", url), { headers: { "x-lucid-token": token } })).json())?.data;
  const until = async (what, fn, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(200)) {
      const v = await fn();
      if (v) return v;
      if (Date.now() > end) throw new Error(`timed out: ${what}`);
    }
  };
  /** The center of a visible control, and whether it is the topmost element there. Of several, the one that is. */
  const center = (sel) => page.evaluate((s) => {
    const shown = [...document.querySelectorAll(s)].filter((n) => n.getBoundingClientRect().width > 0);
    const top = (n) => { const r = n.getBoundingClientRect(); return n.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); };
    const e = shown.find(top) ?? shown[0];
    if (!e) return null;
    e.scrollIntoView({ block: "center" });
    const r = e.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, hit: e.contains(hit), by: hit ? `${hit.tagName}.${hit.className}` : `nothing: its center ${Math.round(x)},${Math.round(y)} is outside the ${innerWidth}x${innerHeight} window` };
  }, sel);
  const topmost = async (sel, where) => {
    const c = await until(`${where}: ${sel} is not shown`, () => center(sel));
    assert(c.hit, `${where}: ${sel} is covered by ${c.by}`);
    return c;
  };
  const click = async (sel, where) => { const c = await topmost(sel, where); await page.mouse.click(c.x, c.y); };
  const type = async (sel, text, where) => {
    const c = await topmost(sel, where);
    await page.mouse.click(c.x, c.y, { count: 3 });
    await page.keyboard.down("Control"); await page.keyboard.press("a"); await page.keyboard.up("Control");
    await page.keyboard.press("Backspace");
    await page.keyboard.type(text);
    assert(await page.$eval(sel, (e) => e.value) === text, `${where}: ${sel} does not hold what was typed`);
  };
  /** Notices and other first-run questions lie over whatever is under them: close them as a user would. */
  const closeNotices = async () => {
    for (let n = 0; n < 12; n++) {
      const x = await center(`.toast .h button[aria-label^=dismiss i], ${SKIP_GATES}`);
      if (!x?.hit) return;
      await page.mouse.click(x.x, x.y);
      await pause(300);
    }
  };
  /** The checks of point 4 in each window size. */
  const surface = async (where, root, controls) => {
    for (const [width, height] of SIZES) {
      await page.setViewport({ width, height });
      await pause(400);
      await closeNotices();
      for (const sel of controls) await topmost(sel, `${where} ${width}x${height}`);
      const found = await page.evaluate(auditBoxes, root, MIN_GAP);
      assert(found.length === 0, `${where} ${width}x${height}: ${found.slice(0, 6).join(" | ")}`);
    }
    await page.setViewport({ width: SIZES[0][0], height: SIZES[0][1] });
    await pause(300);
  };

  // What the page sends to the engine about AskSage and about keys.
  const sent = [];
  page.on("request", (r) => {
    const path = new URL(r.url()).pathname;
    if (r.method() === "POST" && (path === "/api/asksage" || path === "/api/auth/key")) sent.push({ path, body: JSON.parse(r.postData() || "{}") });
  });

  // First run, up to the question about Government CUI, and "yes".
  await page.setViewport({ width: SIZES[0][0], height: SIZES[0][1] });
  await page.goto(url, { waitUntil: "domcontentloaded" });
  await until("the CUI setup dialog did not open", async () => {
    if (await page.$("#govSetup")) return true;
    const next = await center("#govGate [data-gov=yes]") ?? await center(SKIP_GATES);
    if (next?.hit) { await page.mouse.click(next.x, next.y); await pause(400); }
    return false;
  }, 90_000);
  await pause(2000); // the question about a provider can come up over the dialog a moment later

  // 1. The dialog.
  assert(sent.length === 0, `opening the dialog already saved: ${JSON.stringify(sent.map((s) => s.path))}`);
  await surface("CUI setup dialog", "#govSetup .modal", ["#govKey", "#govBase", "#govSetupLater", "#govSetupSave"]);
  await type("#govKey", KEY.a, "CUI setup dialog");
  await type("#govBase", gateways.base("a"), "CUI setup dialog");
  await shot("dialog");
  await click("#govSetupSave", "CUI setup dialog");
  await until("the CUI setup dialog did not close", async () => !(await page.$("#govSetup")));
  assert(sent.length === 1 && sent[0].path === "/api/asksage", `the key and the address were not one request: ${JSON.stringify(sent.map((s) => s.path))}`);
  assert(sent[0].body.key === KEY.a && sent[0].body.baseUrl === gateways.base("a") && sent[0].body.only === true, "that request does not carry the key, the address and the lockdown");
  let now = await stored();
  assert(now.configured && now.base === gateways.base("a") && now.only, `after the dialog: ${JSON.stringify(now)}`);
  await until("the first address was never sent its key", () => gateways.seen.a.has(KEY.a));
  results.dialog = { requests: sent.map((s) => s.path), configured: now.configured };

  // The rest of the first run and the consent banner of the lockdown, then the AskSage card the dialog opens.
  const cardBase = "#settings #asksageBase";
  await until("the AskSage card did not open", async () => {
    const gate = await center(SKIP_GATES);
    if (gate?.hit) { await page.mouse.click(gate.x, gate.y); await pause(400); return false; }
    return (await center(cardBase))?.hit;
  }, 60_000);
  await pause(800);
  const keyField = '#settings .prov-key[data-env="ASKSAGE_API_KEY"]';
  await surface("AskSage card", '#settings .set-body .set-coll[data-sec="asksage"]', [cardBase, "#settings #asksageSaveBase", keyField]);

  // 2. A new address without a key.
  sent.length = 0;
  await type(cardBase, gateways.base("b"), "AskSage card");
  await click("#settings #asksageSaveBase", "AskSage card");
  const notices = new Set();
  await until("a notice", async () => {
    for (const t of await page.evaluate(() => [...document.querySelectorAll(".toast")].map((t) => t.textContent.trim().slice(0, 80)))) notices.add(t);
    return notices.size > 0;
  });
  assert([...notices].some((t) => t.includes("key removed")), `no notice says that the key was removed: ${JSON.stringify([...notices])}`);
  await shot("card-key-removed");
  now = await stored();
  assert(!now.configured && now.base === gateways.base("b"), `after a new address without a key: ${JSON.stringify(now)}`);
  await pause(3000); // the card loads its usage and datasets from the new address
  assert(gateways.seen.b.size === 0, `the new address was sent a key that was entered for another one (${gateways.seen.b.size})`);
  results.moved = { configured: now.configured, keysSentToNewAddress: gateways.seen.b.size };

  // 3. A new address with its key.
  await closeNotices();
  sent.length = 0;
  await type(keyField, KEY.c, "AskSage card");
  await type(cardBase, gateways.base("c"), "AskSage card");
  await click("#settings #asksageSaveBase", "AskSage card");
  await until("the new address with its key was not saved", async () => { const s = await stored(); return s.configured && s.base === gateways.base("c"); });
  assert(sent.length === 1 && sent[0].body.key === KEY.c && sent[0].body.baseUrl === gateways.base("c"), `the key and the address were not one request: ${JSON.stringify(sent.map((s) => s.path))}`);
  await until("the third address was never sent its key", () => gateways.seen.c.has(KEY.c));
  assert(gateways.seen.c.size === 1 && gateways.seen.b.size === 0 && gateways.seen.a.size === 1, "an address was sent a key that was not entered for it");
  results.withKey = { configured: true, keysSent: { a: gateways.seen.a.size, b: gateways.seen.b.size, c: gateways.seen.c.size } };
  await shot("card-with-key");

  // 5. The served bundle.
  const js = await (await fetch(new URL("app.js", url))).text();
  results.served = { oneSave: js.includes("AskSage base URL saved, key removed"), noKeyFirst: !js.includes('saveKey("ASKSAGE_API_KEY"') };
  assert(results.served.oneSave, "the served /app.js does not carry the new code: run `bun run build-renderer` in desktop/");
  assert(results.served.noKeyFirst, "the served /app.js still saves the AskSage key in a request of its own");
  return results;
}

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  try { process.kill(-child.pid, "SIGTERM"); } catch { child.kill("SIGTERM"); }
}

/** Runs `run(page, url)` on a new page of a QA engine: one this starts and stops, with a browser of its own, or
 *  the one the environment names (see the header). `name` names the picture a failed check leaves. */
export async function onQaPage(name, run) {
  const repo = resolve(process.env.LUCID_DEMO_REPO ?? join(HERE, "..", ".."));
  const port = Number(process.env.LUCID_DEMO_PORT ?? 7841);
  const cdpPort = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9351);
  let url = process.env.LUCID_DEMO_URL;
  let browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const temp = mkdtempSync(join(tmpdir(), `lucid-demo-${name}-`));
  let engine = null, chrome = null, browser = null;
  try {
    if (!url) {
      // A key store of the demo's own: the QA engine must not write a master key into a real keyring.
      const held = join(temp, "master-key");
      writeFileSync(join(temp, "secret-tool"), `#!/bin/sh\ncase "$1" in\n  lookup) [ -f '${held}' ] && cat '${held}' || exit 1 ;;\n  search) [ -f '${held}' ] && echo found; exit 0 ;;\n  store) cat > '${held}' ;;\nesac\n`);
      chmodSync(join(temp, "secret-tool"), 0o700);
      engine = spawn("bun", [join(repo, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port)], {
        cwd: repo, stdio: ["ignore", "pipe", "pipe"], detached: true, env: { ...process.env, PATH: `${temp}${delimiter}${process.env.PATH}` },
      });
      let log = "";
      engine.stdout.on("data", (d) => { log += d; });
      engine.stderr.on("data", (d) => { log += d; });
      for (const end = Date.now() + 150_000; !/QA fleet engine ready/.test(log); await pause(300)) {
        if (engine.exitCode !== null) throw new Error(`QA engine exited (${engine.exitCode}):\n${log}`);
        if (Date.now() > end) throw new Error(`QA engine not ready in time:\n${log}`);
      }
      url = `http://127.0.0.1:${port}/`;
    }
    if (!browserURL && !process.env.LUCID_DEMO_CDP_URL) {
      const exe = [process.env.LUCID_DEMO_BROWSER, "/usr/bin/google-chrome", "/usr/bin/chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].find((p) => p && existsSync(p));
      assert(exe, "No browser found; set LUCID_DEMO_BROWSER.");
      chrome = spawn(exe, [`--remote-debugging-port=${cdpPort}`, `--user-data-dir=${join(temp, "profile")}`, "--no-first-run", "--no-default-browser-check", "--window-size=1500,1000", ...(process.env.LUCID_DEMO_BROWSER_ARGS ?? "").split(" ").filter(Boolean), "about:blank"], { stdio: "ignore", detached: true });
      browserURL = `http://127.0.0.1:${cdpPort}`;
      for (const end = Date.now() + 30_000; ; await pause(300)) {
        try { if ((await fetch(`${browserURL}/json/version`)).ok) break; } catch { /* not up yet */ }
        if (Date.now() > end) throw new Error(`the browser did not open CDP on ${cdpPort}`);
      }
    }
    const { default: puppeteer } = await import("puppeteer-core");
    browser = await puppeteer.connect(process.env.LUCID_DEMO_CDP_URL ? { browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL, defaultViewport: null } : { browserURL, defaultViewport: null });
    const page = await browser.newPage();
    await page.bringToFront();
    const out = process.env.LUCID_DEMO_OUT, theme = process.env.LUCID_DEMO_THEME;
    if (theme) await page.evaluateOnNewDocument((t) => localStorage.setItem("lucid.theme", t), theme);
    const shot = async (step) => {
      if (theme) assert(await page.evaluate(() => document.documentElement.dataset.theme) === theme, `the page is not in the theme ${theme}`);
      if (out) await page.screenshot({ path: join(out, `${name}_${theme ?? "default"}_${step}.png`) });
    };
    return await run(page, url, shot).catch(async (e) => {
      if (out) await page.screenshot({ path: join(out, `${name}_failed.png`) }).catch(() => {});
      throw e;
    });
  } finally {
    await browser?.disconnect().catch(() => {});
    killTree(chrome);
    killTree(engine);
    await pause(500);
    rmSync(temp, { recursive: true, force: true });
  }
}

if (process.argv[1]?.endsWith("demo_p_asksage_key_1.mjs")) {
  const gateways = await startGateways();
  try {
    console.log(JSON.stringify(await onQaPage("p_asksage_key_1", (page, url, shot) => verifyAsksageKey(page, url, gateways, shot)), null, 2));
    console.log("P-ASKSAGE-KEY.1 passed: the AskSage key and its address are one save in the CUI setup dialog and on the AskSage card, and no address is sent a key that was entered for another one.");
  } finally { gateways.stop(); }
}
