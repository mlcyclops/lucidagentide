// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_collab_22.mjs
//
// P-COLLAB.22 (ADR-0847): real-browser proof of the Share dock under a managed relay list. Starts its own engine
// (temp HOME, own port, temp LUCID_MANAGED_CONFIG with allowedRelays) and its own headless Chromium with its own
// profile, configures a relay the list does not name, and with real input, wide and narrow in Lucid Dark, wide in Lucid Light:
//   1. the rail's Share button opens the dock;
//   2. the dock shows the policy reason (the join path's text) and the relay form, both topmost at their centers;
//   3. typing an approved relay and pressing Save relay replaces the reason with "Relay ready" and Start sharing;
//   4. the dock passes auditBoxes (ADR-0633) in both states.
// Every check runs and is reported; it fails at the end if any did. Stops only the engine and browser it started.
//
// Run: LUCID_DEMO_CHROME=/path/to/chrome-headless-shell bun desktop/scripts/demo_p_collab_22.mjs

import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dir, "..", "..");
const CHROME = process.env.LUCID_DEMO_CHROME;
if (!CHROME) throw new Error("Set LUCID_DEMO_CHROME to a Chromium or chrome-headless-shell binary (not your everyday browser).");
const REASON = "relay relay.example.org is not in the approved relay list (Acme)";
const LAYOUTS = [
  { name: "wide", width: 1440, height: 840, theme: "lucid-dark" },
  { name: "narrow", width: 1000, height: 720, theme: "lucid-dark" },
  { name: "wide-light", width: 1440, height: 840, theme: "lucid-light" },
];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";

const root = mkdtempSync(join(tmpdir(), "lucid-demo-collab22-"));
const policy = join(root, "managed.json");
writeFileSync(policy, JSON.stringify({ orgName: "Acme", collab: { allowedRelays: ["relay.corp.example:443"] } }));
const free = () => { const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") }); const p = s.port; s.stop(true); return p; };
const port = free();
let token = ""; // read from the page meta once up: an engine without LUCID_MAIN_TOKEN hands its own token to its page
const base = `http://127.0.0.1:${port}`;

const failures = [];
const check = (cond, msg) => { console.log(`  ${cond ? "PASS" : "FAIL"}  ${msg}`); if (!cond) failures.push(msg); return !!cond; };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (path, body) => (await fetch(base + path, { method: body === undefined ? "GET" : "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })).json();

const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
  cwd: REPO,
  env: { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_"))), HOME: join(root, "home"), USERPROFILE: join(root, "home"), PORT: String(port), LUCID_MANAGED_CONFIG: policy, LUCID_DATA_ROOT: join(root, "data") },
  stdout: "ignore",
  stderr: "ignore",
});
let browser = null;
try {
  for (let i = 0; i < 240 && !token; i++) { try { token = /name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base + "/")).text())?.[1] ?? ""; } catch { /* not up yet */ } if (!token) await pause(250); }
  if (!token) throw new Error("the engine did not come up with a page token");
  await api("/api/collab/relay", { url: "wss://relay.example.org" });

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
  // The element matching `sel` (and holding `text`, when given): visible, and topmost at its own center.
  const seen = (sel, text) => page.evaluate((s, t) => {
    const n = [...document.querySelectorAll(s)].find((x) => x.getBoundingClientRect().width > 0 && (!t || x.textContent.includes(t)));
    if (!n) return { found: false };
    const r = n.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { found: true, onTop: !!hit && (n === hit || n.contains(hit)), x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }, sel, text);
  // Scroll the dock with the mouse wheel (real input) until `sel` is topmost at its center, or give up.
  const wheelTo = async (sel) => {
    for (let i = 0; i < 12; i++) {
      const s = await seen(sel);
      if (!s.found || s.onTop) return s;
      const dock = await seen("#shareModal");
      await page.mouse.move(dock.x, dock.y);
      await page.mouse.wheel({ deltaY: 120 });
      await pause(150);
    }
    return seen(sel);
  };
  const clickSel = async (sel) => { const s = await wheelTo(sel); if (!s.found) return false; await page.mouse.click(s.x, s.y); return true; };

  for (const lay of LAYOUTS) {
    console.log(`\n[${lay.name} ${lay.width}x${lay.height}]`);
    await api("/api/collab/relay", { url: "wss://relay.example.org" });
    await page.setViewport({ width: lay.width, height: lay.height });
    await api("/api/settings", { theme: lay.theme });
    await page.goto(base + "/", { waitUntil: "domcontentloaded" });
    await page.evaluate((t) => localStorage.setItem("lucid.theme", t), lay.theme);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#railShare", { timeout: 30_000 });
    // First-run gates (email, role, coach cards) arrive over the first seconds; clear them until none shows.
    for (let quiet = 0; quiet < 3;) { quiet = (await passGates()) ? 0 : quiet + 1; await pause(600); }
    check(await page.evaluate((t) => document.documentElement.dataset.theme === t, lay.theme), `${lay.name}: the ${lay.theme} theme is applied`);

    check(await clickSel("#railShare"), `${lay.name}: the rail Share button is visible and clickable`);
    await page.waitForSelector("#shareModal", { visible: true, timeout: 60_000 }).catch(() => {});
    await page.waitForFunction(() => !!document.querySelector("#shareModal #shareRelayUrl"), { timeout: 60_000 }).catch(() => {});
    const reason = await seen("#shareModal .share-setup-note span", REASON);
    check(reason.found && reason.onTop, `${lay.name}: the dock shows the policy reason, topmost ("${REASON}")`);
    const form = await wheelTo("#shareModal #shareRelayUrl");
    check(form.found && form.onTop, `${lay.name}: the relay form is shown, topmost`);
    if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `collab22-${lay.name}-refused.png`) });
    const audit1 = await page.evaluate(auditBoxes, "#shareModal", MIN_GAP);
    check(audit1.length === 0, `${lay.name}: auditBoxes on the refused state${audit1.length ? `: ${audit1.slice(0, 3).join("; ")}` : ""}`);

    if (form.found) {
      await page.mouse.click(form.x, form.y);
      await page.keyboard.type("wss://relay.corp.example");
      check(await clickSel("#shareModal [data-share-relay-save]"), `${lay.name}: Save relay is clickable`);
      await page.waitForFunction(() => !!document.querySelector("#shareModal .share-ready-note"), { timeout: 60_000 }).catch(() => {});
      const ready = await seen("#shareModal .share-ready-note", "relay.corp.example");
      const start = await wheelTo("#shareModal [data-share-start]");
      check(ready.found && start.found && start.onTop, `${lay.name}: an approved relay replaces the reason with Relay ready and a topmost Start sharing`);
      check(!(await seen("#shareModal .share-setup-note span", REASON)).found, `${lay.name}: the reason is gone`);
      const audit2 = await page.evaluate(auditBoxes, "#shareModal", MIN_GAP);
      check(audit2.length === 0, `${lay.name}: auditBoxes on the approved state${audit2.length ? `: ${audit2.slice(0, 3).join("; ")}` : ""}`);
    }
    if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `collab22-${lay.name}.png`) });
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

if (failures.length) { console.error(`\nP-COLLAB.22 UI demo: ${failures.length} check(s) failed.`); process.exit(1); }
console.log("\nP-COLLAB.22 UI demo passed: the Share dock shows the managed policy reason with the relay form, and an approved relay clears it, wide and narrow (dark) and wide (light).");
