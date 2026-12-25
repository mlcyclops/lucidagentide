// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_clonehost_1.mjs
//
// P-FLEET.L21 (ADR-0846): real-browser proof that a token typed in a clone form belongs to the host it was typed
// for. Against an isolated QA engine (start_qa_fleet.mjs), in both forms (the grid's New agent card and the
// orbit's New agent panel), at a wide and a narrow window, in the dark and the light theme, with real keystrokes:
//   1. a token typed for https://example.com stays while the address changes path on that host;
//   2. moving the address to example.org clears the token field, and the line "Token cleared: it was typed for
//      example.com." is shown and is the topmost element at its center;
//   3. a token typed again for example.org is sent with patHost "example.org" (the spawn request is answered by
//      this script, so nothing is cloned and nothing leaves the machine);
//   4. an ssh address sends no token;
//   5. the cleared line passes the spacing audit (auditBoxes, ADR-0633); other gaps in the form are counted, not judged;
//   6. the served /app.js carries this change (ADR-0260): onAddressChanged and data-spawn-pat-note present.
// Stills are written to LUCID_DEMO_SHOTS (default: <tmp>/lucid-demo-p-clonehost-1), in run order.
//
// Run: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, open the URL in a separate Chromium with its own
// profile and remote debugging, then
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_clonehost_1.mjs

import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const THEMES = ["lucid-dark", "lucid-light"];
const HOME_KEY = "lucid.fleetHome.v1";
const NOTE = "Token cleared: it was typed for example.com.";
const SERVED_PRESENT = ["onAddressChanged", "data-spawn-pat-note", "data-spawnp-pat-note"];
const FORMS = {
  grid: { home: "grid", root: ".fleet-spawn-card", open: "#fleetDock [data-fleet-add]", more: ".fleet-spawn-card [data-spawn-more] > summary", repo: "[data-spawn-repo]", pat: "[data-spawn-pat]", note: "[data-spawn-pat-note]", go: "[data-spawn-go]" },
  orbit: { home: "orbit", root: "#orbitView [data-orbit-panel-body]", open: "#orbitView [data-orbit-spawn]", more: "#orbitView .orbit-spawn-more > summary", repo: "[data-spawnp-repo]", pat: "[data-spawnp-pat]", note: "[data-spawnp-pat-note]", go: "[data-spawnp-go]" },
};

export async function verifyCloneHost(page, shots = join(tmpdir(), "lucid-demo-p-clonehost-1")) {
  mkdirSync(shots, { recursive: true });
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const until = async (read, what, ms = 6000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v) return v;
      if (Date.now() > end) throw new Error(what);
      await pause(100);
    }
  };
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const cdp = await page.createCDPSession();
  const token = () => page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = async (path, body) => {
    const t = await token();
    return page.evaluate(async (p, b, tk) => (await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": tk }, body: b ? JSON.stringify(b) : undefined })).json(), path, body ?? null, t);
  };

  // Every spawn request is answered here: the body is recorded and nothing is cloned.
  const spawns = [];
  await page.setRequestInterception(true);
  const onRequest = (req) => {
    if (req.method() === "POST" && new URL(req.url()).pathname === "/api/fleet/spawn") {
      spawns.push(JSON.parse(req.postData() || "{}"));
      void req.respond({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true, data: { ok: false, reason: "Demo: request recorded, nothing cloned." } }) });
    } else void req.continue();
  };
  page.on("request", onRequest);

  const center = (sel) => page.$eval(sel, (e) => {
    e.scrollIntoView({ block: "center" });
    const r = e.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, w: r.width, onTop: !!hit && (hit === e || e.contains(hit)) };
  });
  const click = async (sel) => {
    for (const b of await page.$$("#toasts .toast .h button")) await b.click().catch(() => {});
    const c = await center(sel);
    assert(c.w > 0 && c.onTop, `${sel} is not on top at its center`);
    await page.mouse.click(c.x, c.y);
  };
  const passGates = async () => {
    // The tour card shows a moment after boot, so keep looking until nothing has shown for a while.
    for (let i = 0, quiet = 0; i < 20 && quiet < 5; i++) {
      await pause(300);
      if (await page.$(".coach-catch")) { await page.keyboard.press("Escape"); quiet = 0; continue; }
      const hit = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      }, "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button");
      quiet = hit ? 0 : quiet + 1;
    }
  };
  const surfaces = () => page.evaluate(() => {
    const d = document.getElementById("fleetDock");
    const o = document.getElementById("orbitView");
    return { dock: !d ? "none" : d.hidden ? "hidden" : "shown", orbit: !!o && !o.hidden && o.classList.contains("open") };
  });
  const clear = async () => {
    for (let i = 0; i < 4; i++) {
      const s = await surfaces();
      if (s.dock === "none" && !s.orbit) return;
      await click(s.orbit ? "#orbitView [data-orbit-close]" : "#ctFleet");
      await pause(450);
    }
  };
  /** Replace a field's text with real keystrokes, as a person would. */
  const typeInto = async (root, sel, text) => {
    await click(`${root} ${sel}`);
    await page.keyboard.down("Control"); await page.keyboard.press("a"); await page.keyboard.up("Control");
    await page.keyboard.press("Backspace");
    if (text) await page.keyboard.type(text, { delay: 8 });
  };
  /** Edit the end of a field: `back` Backspaces, then `text`, so every step in between stays on the same host. */
  const editEnd = async (root, sel, back, text) => {
    await click(`${root} ${sel}`);
    await page.keyboard.press("End");
    for (let i = 0; i < back; i++) await page.keyboard.press("Backspace");
    await page.keyboard.type(text, { delay: 8 });
  };
  const field = (root, sel) => page.$eval(`${root} ${sel}`, (e) => e.value);
  const noteShown = (f) => page.evaluate((sel) => {
    const n = document.querySelector(sel);
    if (!n || n.hidden || !n.getBoundingClientRect().width) return null;
    const r = n.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { text: n.textContent, onTop: !!hit && (hit === n || n.contains(hit)) };
  }, f.note.startsWith("#") ? f.note : `${f.root} ${f.note}`);

  const homeBefore = await page.evaluate((k) => localStorage.getItem(k), HOME_KEY);
  const results = [];
  let step = 0;
  const shot = async (label) => {
    const path = join(shots, `${String(++step).padStart(2, "0")}-${label}.png`);
    await page.screenshot({ path });
    return path;
  };
  try {
    for (const theme of THEMES) {
      await api("/api/settings", { theme });
      await page.evaluate((t) => localStorage.setItem("lucid.theme", t), theme);
      for (const size of SIZES) {
        await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
        for (const [name, f] of Object.entries(FORMS)) {
          const label = `${name}-${size.name}-${theme}`;
          await page.reload({ waitUntil: "networkidle2" });
          await until(async () => (await page.evaluate(() => document.documentElement.dataset.theme)) === theme, `${label}: the theme did not apply`, 15_000);
          await passGates();
          await page.evaluate((k, v) => localStorage.setItem(k, v), HOME_KEY, f.home);
          await clear();
          await click("#ctFleet");
          await until(async () => { const s = await surfaces(); return name === "grid" ? s.dock === "shown" : s.orbit; }, `${label}: the Fleet button did not open the ${name}`);
          await pause(400);
          await click(f.open);
          await page.waitForSelector(f.root, { visible: true, timeout: 5000 });
          await click(f.more);
          // 1. bound to example.com, kept across a path change on that host
          await typeInto(f.root, f.repo, "https://example.com/acme/widget");
          await typeInto(f.root, f.pat, "tok1");
          await editEnd(f.root, f.repo, "widget".length, "other.git");
          assert((await field(f.root, f.repo)) === "https://example.com/acme/other.git", `${label}: the address edit did not land`);
          assert((await field(f.root, f.pat)) === "tok1", `${label}: a path change on the same host cleared the token`);
          // 2. another host clears it and says so
          await typeInto(f.root, f.repo, "https://example.org/acme/widget");
          assert((await field(f.root, f.pat)) === "", `${label}: moving the address to example.org kept the token`);
          const note = await until(() => noteShown(f), `${label}: no line says the token was cleared`);
          assert(note.text === NOTE && note.onTop, `${label}: the cleared line is wrong or covered (${JSON.stringify(note)})`);
          // The audit is held to the line this change adds; the form's older gaps are listed, not judged here.
          const audit = await page.evaluate(auditBoxes, f.root, MIN_GAP);
          const spacing = audit.filter((v) => v.includes("Token cleared"));
          assert(!spacing.length, `${label}: spacing audit failed on the cleared line: ${spacing.slice(0, 4).join("; ")}`);
          const clearedStill = await shot(`${label}-cleared`);
          // 3. typed again for example.org: sent with that host
          await typeInto(f.root, f.pat, "tok2");
          assert(!(await noteShown(f)), `${label}: the cleared line outlived a new token`);
          let n = spawns.length;
          await click(`${f.root} ${f.go}`);
          const sent = await until(() => spawns.length > n && spawns[spawns.length - 1], `${label}: the form sent no spawn request`);
          assert(sent.pat === "tok2" && sent.patHost === "example.org", `${label}: the token went out without its host (${JSON.stringify({ ...sent, pat: sent.pat ? "set" : undefined })})`);
          const sentStill = await shot(`${label}-sent`);
          // 4. an ssh address sends no token
          await page.waitForFunction((sel) => !document.querySelector(sel)?.disabled, { timeout: 5000 }, `${f.root} ${f.go}`);
          await typeInto(f.root, f.repo, "https://example.org/acme/widget");
          await typeInto(f.root, f.pat, "tok3");
          await typeInto(f.root, f.repo, "git@example.org:acme/widget.git");
          n = spawns.length;
          await click(`${f.root} ${f.go}`);
          const ssh = await until(() => spawns.length > n && spawns[spawns.length - 1], `${label}: the ssh spawn sent no request`);
          assert(ssh.pat === undefined && ssh.patHost === undefined, `${label}: an ssh address carried a token`);
          results.push({ form: name, size: size.name, theme, note: note.text, olderGaps: audit.length, sent: { patHost: sent.patHost }, ssh: "no token", stills: [clearedStill, sentStill] });
        }
      }
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    // 6. the served bytes
    const served = await page.evaluate(async () => (await fetch("/app.js")).text());
    for (const m of SERVED_PRESENT) assert(served.includes(m), `the served /app.js lacks ${m}: rebuild with cd desktop && bun run build-renderer`);
  } finally {
    page.off("pageerror", onError);
    page.off("request", onRequest);
    await page.setRequestInterception(false).catch(() => {});
    await page.evaluate((k, v) => { if (v === null) localStorage.removeItem(k); else localStorage.setItem(k, v); }, HOME_KEY, homeBefore).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_clonehost_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyCloneHost(page, process.env.LUCID_DEMO_SHOTS || undefined), null, 2));
    console.log("P-FLEET.L21 passed: in both clone forms, wide and narrow, dark and light, a typed token stays on its host, is cleared with one line when the address moves to another host, is sent with the host it was typed for, and never goes with an ssh address.");
  } finally { await browser.disconnect(); }
}
