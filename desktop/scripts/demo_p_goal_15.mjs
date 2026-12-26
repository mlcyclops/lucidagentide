// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_goal_15.mjs
//
// P-GOAL.15 (ADR-0845): real-browser proof of the Engineering Reports archive and restore notices. Starts its own
// engine (temp HOME, own port, a temp workspace whose loops folder has the same report name on both shelves) and its
// own headless Chromium with its own profile. With real input, wide and narrow, in Lucid Dark and Lucid Light:
//   1. the rail's Reports button opens the panel;
//   2. the Archive and Restore buttons are topmost at their centers and have an accessible name;
//   3. a mouse click and Tab then Enter each press them, and each shows "Not archived" / "Not restored", topmost;
//   4. both files stay as they were;
//   5. the panel passes auditBoxes (ADR-0633) with the notice shown;
//   6. focus moves into the panel on open; Esc closes it and focus returns to the rail button.
// Every check runs and is reported; it fails at the end if any did. Stops only the engine and browser it started.
//
// Run: LUCID_DEMO_CHROME=/path/to/chrome-headless-shell bun desktop/scripts/demo_p_goal_15.mjs

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dir, "..", "..");
const CHROME = process.env.LUCID_DEMO_CHROME;
if (!CHROME) throw new Error("Set LUCID_DEMO_CHROME to a Chromium or chrome-headless-shell binary (not your everyday browser).");
const LAYOUTS = [
  { name: "wide-dark", width: 1440, height: 900, theme: "lucid-dark" },
  { name: "narrow-dark", width: 1000, height: 720, theme: "lucid-dark" },
  { name: "wide-light", width: 1440, height: 900, theme: "lucid-light" },
  { name: "narrow-light", width: 1000, height: 720, theme: "lucid-light" },
];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";

const root = mkdtempSync(join(tmpdir(), "lucid-demo-goal15-"));
const home = join(root, "home"), ws = join(root, "ws"), loops = join(ws, ".omp", "loops");
const ACTIVE = "# After-Action Report: Same name report\n\nactive copy\n", ARCHIVED = "# After-Action Report: Same name report\n\narchived copy\n";
mkdirSync(join(loops, "archived"), { recursive: true });
mkdirSync(join(home, ".omp"), { recursive: true });
writeFileSync(join(loops, "aaa-same.report.md"), ACTIVE);
writeFileSync(join(loops, "archived", "aaa-same.report.md"), ARCHIVED);
writeFileSync(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws }));
const free = () => { const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") }); const p = s.port; s.stop(true); return p; };
const port = free();
const base = `http://127.0.0.1:${port}`;
let token = "";

const failures = [];
const check = (cond, msg) => { console.log(`  ${cond ? "PASS" : "FAIL"}  ${msg}`); if (!cond) failures.push(msg); return !!cond; };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (path, body) => (await fetch(base + path, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify(body) })).json();

const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
  cwd: REPO,
  env: { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_"))), HOME: home, USERPROFILE: home, PORT: String(port), LUCID_DATA_ROOT: join(root, "data"), LUCID_NET_PROBE_URL: `${base}/` }, // the network probe hits this engine, so the run never depends on the live network
  stdout: "ignore",
  stderr: "ignore",
});
let browser = null;
try {
  for (let i = 0; i < 240 && !token; i++) { try { token = /name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base + "/")).text())?.[1] ?? ""; } catch { /* not up yet */ } if (!token) await pause(250); }
  if (!token) throw new Error("the engine did not come up with a page token");

  const { default: puppeteer } = await import("puppeteer-core");
  browser = await puppeteer.launch({ executablePath: CHROME, headless: true, userDataDir: join(root, "profile"), args: ["--no-sandbox", "--no-first-run"] });
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));

  const passGates = async () => {
    for (let i = 0; i < 6; i++) {
      const box = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        if (!b) return null;
        const r = b.getBoundingClientRect();
        return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      }, GATES);
      if (!box) return i > 0;
      await page.mouse.click(box.x, box.y);
      await pause(300);
    }
    return true;
  };
  // The element matching `sel` (and holding `text`, when given): visible, topmost at its own center, and its name.
  const seen = (sel, text) => page.evaluate((s, t) => {
    const n = [...document.querySelectorAll(s)].find((x) => x.getBoundingClientRect().width > 0 && (!t || x.textContent.includes(t)));
    if (!n) return { found: false };
    const r = n.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { found: true, onTop: !!hit && (n === hit || n.contains(hit)), x: r.left + r.width / 2, y: r.top + r.height / 2, name: (n.getAttribute("aria-label") || n.textContent || "").trim() };
  }, sel, text);
  const dismissNotices = async () => {
    for (let i = 0; i < 8; i++) {
      const b = await seen("#toasts .toast .h button");
      if (!b.found || !b.onTop) return;
      await page.mouse.click(b.x, b.y);
      await pause(400);
    }
  };
  const notice = async (text) => {
    await page.waitForFunction((t) => [...document.querySelectorAll("#toasts .toast")].some((x) => x.textContent.includes(t)), { timeout: 10_000 }, text).catch(() => {});
    return seen("#toasts .toast", text);
  };
  // Tab until `sel` has focus (real key presses), at most 80 steps.
  const tabTo = async (sel) => {
    for (let i = 0; i < 80; i++) {
      if (await page.evaluate((s) => !!document.activeElement?.matches(s), sel)) return true;
      await page.keyboard.press("Tab");
    }
    return false;
  };
  const filesKept = () => readFileSync(join(loops, "aaa-same.report.md"), "utf8") === ACTIVE && readFileSync(join(loops, "archived", "aaa-same.report.md"), "utf8") === ARCHIVED;

  for (const lay of LAYOUTS) {
    console.log(`\n[${lay.name} ${lay.width}x${lay.height}]`);
    await page.setViewport({ width: lay.width, height: lay.height });
    await api("/api/settings", { theme: lay.theme });
    await page.goto(base + "/", { waitUntil: "domcontentloaded" });
    await page.evaluate((t) => localStorage.setItem("lucid.theme", t), lay.theme);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#railReports", { timeout: 30_000 });
    for (let quiet = 0; quiet < 3;) { quiet = (await passGates()) ? 0 : quiet + 1; await pause(600); }
    check(await page.evaluate((t) => document.documentElement.dataset.theme === t, lay.theme), `${lay.name}: the ${lay.theme} theme is applied`);

    const rail = await seen("#railReports");
    check(rail.found && rail.onTop, `${lay.name}: the rail Reports button is topmost`);
    await page.mouse.click(rail.x, rail.y);
    await page.waitForSelector(".reports-modal [data-rp-archive]", { visible: true, timeout: 30_000 }).catch(() => {});
    check(await page.evaluate(() => !!document.activeElement?.closest(".reports-modal")), `${lay.name}: focus moves into the panel when it opens`);

    for (const [tab, sel, text, label] of [["active", "[data-rp-archive]", "Not archived", "Archive"], ["archived", "[data-rp-restore]", "Not restored", "Restore"]]) {
      if (tab === "archived") {
        const t = await seen('#rpTabs [data-tab="archived"]');
        await page.mouse.click(t.x, t.y);
        await page.waitForSelector(`.reports-modal ${sel}`, { visible: true, timeout: 30_000 }).catch(() => {});
      }
      await dismissNotices();
      const btn = await seen(`.reports-modal ${sel}`);
      check(btn.found && btn.onTop, `${lay.name}: the ${label} button is topmost`);
      check(btn.found && btn.name.length > 0, `${lay.name}: the ${label} button has an accessible name ("${btn.name ?? ""}")`);
      if (btn.found) await page.mouse.click(btn.x, btn.y);
      const n1 = await notice(text);
      check(n1.found && n1.onTop, `${lay.name}: a click on ${label} shows "${text}", topmost`);
      const audit = await page.evaluate(auditBoxes, ".reports-modal", MIN_GAP);
      check(audit.length === 0, `${lay.name}: auditBoxes on the panel with "${text}" shown${audit.length ? `: ${audit.slice(0, 3).join("; ")}` : ""}`);
      if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `goal15-${lay.name}-${tab}.png`) });
      await dismissNotices();
      check(await tabTo(`.reports-modal ${sel}`), `${lay.name}: Tab reaches the ${label} button`);
      await page.keyboard.press("Enter");
      const n2 = await notice(text);
      check(n2.found && n2.onTop, `${lay.name}: Enter on ${label} shows "${text}", topmost`);
      check(filesKept(), `${lay.name}: both files are unchanged after ${label}`);
    }
    await page.keyboard.press("Escape");
    await pause(400);
    check(!(await page.$(".reports-modal")), `${lay.name}: Esc closes the panel`);
    check(await page.evaluate(() => document.activeElement?.id === "railReports"), `${lay.name}: focus returns to the rail Reports button`);
  }
  check(errors.length === 0, `no page errors${errors.length ? `: ${errors.slice(0, 2).join("; ")}` : ""}`);
} catch (e) {
  check(false, `demo error: ${e?.message ?? e}`);
} finally {
  await browser?.close().catch(() => {});
  engine.kill();
  await engine.exited;
  rmSync(root, { recursive: true, force: true });
}

if (failures.length) { console.error(`\nP-GOAL.15 UI demo: ${failures.length} check(s) failed.`); process.exit(1); }
console.log("\nP-GOAL.15 UI demo passed: Archive and Restore say when a report of the same name is on the other shelf, by mouse and keyboard, wide and narrow, dark and light.");
