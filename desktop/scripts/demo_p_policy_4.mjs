// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_policy_4.mjs
//
// P-POLICY.4 (ADR-0843): real-browser proof of what Settings > Network Whitelist says when a saved network file
// cannot be read. It boots its own QA engine (start_qa_fleet.mjs, temp home) and its own headless Chromium with a
// temp profile, and with real mouse input proves, at a wide and a narrow window, in Lucid Dark and Lucid Light:
//   1. with an unreadable whitelist file the card says that the saved list could not be read, that every site asks,
//      and where the file is; the line is on top at its center, nothing in it is cut off, both toggles are off, and
//      the card passes the spacing audit (auditBoxes, ADR-0633);
//   2. looking at the card writes nothing: the file still holds its old text and there is no copy.
// Then once: turning "Allow all" on with a click writes a new file, keeps the old text beside it as .bad, and the
// line is gone; with readable files the line never shows; an unreadable egress file is named too; the preview loads
// the URL parser's text of the address that was asked about; the served /app.js and /styles.css carry the change.
//
// Run (build the renderer first): cd desktop && bun run build-renderer && cd .. && node desktop/scripts/demo_p_policy_4.mjs
// Env: LUCID_DEMO_BROWSER (browser executable), LUCID_DEMO_PORT (7843), LUCID_DEMO_SHOTS=<folder> saves stills.

import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const PORT = Number(process.env.LUCID_DEMO_PORT ?? 7843);
const URL_ = `http://127.0.0.1:${PORT}/`;
const SHOTS = process.env.LUCID_DEMO_SHOTS;
const SIZES = [{ name: "wide", width: 1440, height: 900 }, { name: "narrow", width: 940, height: 600 }];
const THEMES = ["lucid-dark", "lucid-light"];
const CARD = '#settings .set-coll[data-sec="whitelist"]';
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";
const CUT = '{"version":1,"entries":[{"id":"w1","kind":"domain","pattern":"example.com"';

const assert = (ok, message) => { if (!ok) throw new Error(message); };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(read, what, ms = 15_000) {
  for (const end = Date.now() + ms; ; await pause(100)) {
    const v = await read();
    if (v) return v;
    assert(Date.now() < end, what);
  }
}

async function bootEngine() {
  const child = spawn("bun", [join(HERE, "fleet_demo", "start_qa_fleet.mjs"), String(PORT)], { stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  for (const s of [child.stdout, child.stderr]) s.on("data", (d) => { log += d; });
  await until(() => { assert(child.exitCode === null, `the QA engine exited:\n${log}`); return /QA fleet engine ready/.test(log); }, "the QA engine did not start", 150_000);
  const { root } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${PORT}`, "fleet.json"), "utf8"));
  return { child, omp: join(root, "home", ".omp") };
}

export async function verifyPolicy4(page, omp) {
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const whitelist = join(omp, "lucid-whitelist.json");
  const egress = join(omp, "lucid-egress.json");
  const copies = () => readdirSync(omp).filter((n) => n.startsWith("lucid-whitelist.json.") && n.endsWith(".bad"));
  const shot = async (name) => { if (SHOTS) await page.screenshot({ path: join(SHOTS, `policy4-${name}.png`) }); };
  const passGates = async () => {
    for (let quiet = 0; quiet < 3; await pause(250)) {
      const hit = await page.evaluate((sel) => { const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0); b?.click(); return !!b; }, GATES);
      quiet = hit ? 0 : quiet + 1;
    }
  };
  const center = (sel) => page.$eval(sel, (e) => {
    e.scrollIntoView({ block: "center" });
    const r = e.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    return { x, y, onTop: e.contains(document.elementFromPoint(x, y)) };
  });
  const click = async (sel, what) => {
    await until(() => page.evaluate((s) => (document.querySelector(s)?.getClientRects().length ?? 0) > 0, sel), `${what} is not shown`);
    const c = await center(sel);
    assert(c.onTop, `${what} is covered`);
    await page.mouse.click(c.x, c.y);
  };
  const openCard = async () => {
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 30_000 });
    await passGates();
    await click('.rail-btn[data-rail="settings"]', "the Settings button");
    await click('#settings .set-nav-it[data-set-cat="security"]', "the Security category");
    await pause(500);
    if (!(await page.$eval(CARD, (c) => c.classList.contains("open")))) await click(`${CARD} > .set-coll-h`, "the Network Whitelist card");
    await until(() => page.evaluate((s) => (document.querySelector(`${s} #wlAllowAll`)?.getClientRects().length ?? 0) > 0, CARD), "the card did not open");
    await pause(700); // the card repaints once its data is in
  };
  const line = () => page.evaluate((s) => document.querySelector(`${s} #wlUnreadable`)?.textContent.trim() ?? null, CARD);
  const toggles = () => page.evaluate(() => [document.querySelector("#wlAllowSearch").checked, document.querySelector("#wlAllowAll").checked]);

  rmSync(egress, { force: true });
  for (const size of SIZES) {
    await page.setViewport({ width: size.width, height: size.height });
    for (const theme of THEMES) {
      const id = `${size.name}-${theme}`;
      writeFileSync(whitelist, CUT);
      await page.evaluate(async (t) => {
        localStorage.setItem("lucid.theme", t);
        const token = document.querySelector('meta[name="lucid-token"]').content;
        await fetch("/api/settings", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify({ theme: t }) });
      }, theme);
      await openCard();
      await until(() => page.evaluate((t) => document.documentElement.dataset.theme === t, theme), `${id}: the theme did not apply`);
      const text = await line();
      assert(text?.includes("could not be read") && text.includes("every site asks") && text.includes(whitelist), `${id}: the line is missing or incomplete: ${text}`);
      assert((await center("#wlUnreadable")).onTop, `${id}: the line is covered`);
      const look = await page.$eval("#wlUnreadable", (e) => {
        const n = e.getBoundingClientRect();
        const inside = [...e.querySelectorAll("span, code")].every((x) => [...x.getClientRects()].every((r) => r.left >= n.left && r.right <= n.right && r.bottom <= n.bottom));
        return { inside, wide: e.scrollWidth > e.clientWidth + 1, color: getComputedStyle(e).color, bg: getComputedStyle(e).backgroundColor };
      });
      assert(look.inside && !look.wide, `${id}: text leaves the note`);
      assert(look.color !== look.bg, `${id}: the text has the color of its background`);
      assert((await toggles()).join() === "false,false", `${id}: a toggle shows on`);
      const spacing = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      assert(!spacing.length, `${id}: spacing: ${spacing.slice(0, 4).join("; ")}`);
      assert(readFileSync(whitelist, "utf8") === CUT && !copies().length, `${id}: looking at the card changed the file`);
      await shot(id);
      console.log(`  ok ${id}`);
    }
  }

  // The user's own change writes a new file and keeps the old text.
  await click("#wlAllowAll", "Allow all");
  await until(async () => (await line()) === null, "the line is still there after a change");
  assert(copies().map((n) => readFileSync(join(omp, n), "utf8")).join() === CUT, "the old text was not kept");
  assert(JSON.parse(readFileSync(whitelist, "utf8")).posture.allowAll === true, "Allow all was not saved");
  await openCard();
  assert((await line()) === null && (await toggles())[1], "with readable files the line must not show");
  console.log("  ok a change writes a new file, keeps the old text and removes the line");

  writeFileSync(egress, "{");
  await openCard();
  assert((await line())?.includes(`File: ${egress}`), "the unreadable egress file is not named");
  await shot("egress-file");
  const readable = readFileSync(whitelist, "utf8");
  writeFileSync(whitelist, CUT);
  await openCard();
  assert((await line())?.includes(`Files: ${whitelist}, ${egress}`), "two unreadable files are not both named");
  await shot("two-files");
  rmSync(egress);
  writeFileSync(whitelist, readable);
  console.log("  ok the unreadable egress file is named, and both files when there are two");

  // P-POLICY.7 (ADR-0857): an always-ask entry that cannot be read is named on the line; a whitelist entry that is
  // left out is named on its own line, and looking at the card writes nothing.
  const kept = JSON.parse(readable);
  const left = JSON.stringify({ ...kept, entries: [...(kept.entries ?? []), { id: "p7", kind: "domain", pattern: "docs.example.org", zone: "external", scope: "projct", project: "/a" }] });
  for (const size of SIZES) {
    await page.setViewport({ width: size.width, height: size.height });
    for (const theme of THEMES) {
      const id = `p7-${size.name}-${theme}`;
      await page.evaluate(async (t) => {
        localStorage.setItem("lucid.theme", t);
        const token = document.querySelector('meta[name="lucid-token"]').content;
        await fetch("/api/settings", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify({ theme: t }) });
      }, theme);
      writeFileSync(egress, JSON.stringify({ allowHosts: [], alwaysAskHosts: ["example.com", "https://*.example.org"] }));
      await openCard();
      await until(() => page.evaluate((t) => document.documentElement.dataset.theme === t, theme), `${id}: the theme did not apply`);
      const pin = await line();
      assert(pin?.includes(`File: ${egress}.`) && pin.includes('The always-ask entry "https://*.example.org" cannot be read.'), `${id}: the entry is not named: ${pin}`);
      assert((await center("#wlUnreadable")).onTop, `${id}: the line is covered`);
      let spacing = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      assert(!spacing.length, `${id}: spacing: ${spacing.slice(0, 4).join("; ")}`);
      await shot(`${id}-always-ask-entry`);
      rmSync(egress);
      writeFileSync(whitelist, left);
      await openCard();
      const named = await page.evaluate((s) => document.querySelector(`${s} #wlProblems`)?.textContent.trim() ?? null, CARD);
      assert(named === 'The whitelist entry "docs.example.org" cannot be read, so it is not used.', `${id}: the left-out entry is not named: ${named}`);
      assert((await line()) === null, `${id}: a readable file shows the unreadable line`);
      assert((await center("#wlProblems")).onTop, `${id}: the entry line is covered`);
      spacing = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      assert(!spacing.length, `${id}: spacing: ${spacing.slice(0, 4).join("; ")}`);
      assert(readFileSync(whitelist, "utf8") === left, `${id}: looking at the card changed the file`);
      await shot(`${id}-left-out-entry`);
      writeFileSync(whitelist, readable);
    }
  }
  console.log("  ok entries that cannot be read are named, wide and narrow, dark and light");

  // P-POLICY.7: a change that cannot be saved (the list folder refuses the lock) says so and changes nothing.
  if (process.platform !== "win32" && process.getuid?.() !== 0) {
    const text = readFileSync(whitelist, "utf8");
    await openCard();
    const was = (await toggles())[1];
    chmodSync(omp, 0o500);
    try {
      await click("#wlAllowAll", "Allow all");
      await until(() => page.evaluate(() => [...document.querySelectorAll("#toasts .toast")].some((t) => t.textContent.includes("Not saved"))), "no Not saved message");
      await pause(800); // the message slides in
      await shot("p7-not-saved");
      await until(async () => (await toggles())[1] === was, "the switch shows a change that was not saved");
    } finally { chmodSync(omp, 0o700); }
    assert(readFileSync(whitelist, "utf8") === text, "the file changed");
    console.log("  ok a change that cannot be saved says Not saved and changes nothing");
  }

  // The preview: the frame gets the parser's text of the address.
  await page.reload({ waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input", { visible: true, timeout: 30_000 });
  await passGates();
  await page.setViewport({ width: 1440, height: 900 });
  await click('.rail-btn[data-rail="preview"]', "the Preview button");
  await click("#prevPath", "the preview address field");
  await page.keyboard.type("https://EXAMPLE.com:443/a b/../docs?q=1");
  await click("#prevOpen", "Open");
  const src = await until(() => page.evaluate(() => [...document.querySelectorAll("iframe")].map((f) => f.src).find((s) => s.includes("example.com"))), "the preview did not load the address");
  assert(src === "https://example.com/docs?q=1", `the preview loads ${src}`);
  await pause(1500);
  await shot("preview");
  console.log(`  ok the preview loads ${src}`);
  assert(!errors.length, `page errors: ${errors.join(" | ")}`);
}

if (process.argv[1]?.endsWith("demo_p_policy_4.mjs")) {
  const exe = [process.env.LUCID_DEMO_BROWSER, "/usr/lib/chromium/chromium", "/usr/bin/chromium", "/Applications/Chromium.app/Contents/MacOS/Chromium"].find((p) => p && existsSync(p));
  assert(exe, "Set LUCID_DEMO_BROWSER to a Chromium executable.");
  if (SHOTS) mkdirSync(SHOTS, { recursive: true });
  const profile = mkdtempSync(join(tmpdir(), "lucid-demo-policy4-"));
  let engine, browser;
  try {
    engine = await bootEngine();
    const [js, css] = await Promise.all(["app.js", "styles.css"].map(async (f) => (await fetch(URL_ + f)).text()));
    assert(js.includes("wlUnreadable") && !js.includes("encodeURI(remoteUrl)"), "the served /app.js is not this build: run build-renderer");
    assert(css.includes(".set-note.warn code"), "the served /styles.css is not this build");
    console.log("  ok served bytes");
    browser = await puppeteer.launch({ executablePath: exe, headless: true, userDataDir: profile, args: ["--no-first-run"] });
    const page = await browser.newPage();
    await page.goto(URL_, { waitUntil: "domcontentloaded" });
    await verifyPolicy4(page, engine.omp);
    console.log("P-POLICY.4 passed.");
  } catch (e) {
    console.error(`P-POLICY.4 FAILED: ${e?.stack ?? e}`);
    process.exitCode = 1;
  } finally {
    await browser?.close().catch(() => {});
    if (engine) { const gone = new Promise((r) => engine.child.once("exit", r)); engine.child.kill("SIGTERM"); await gone; }
    rmSync(profile, { recursive: true, force: true });
  }
}
