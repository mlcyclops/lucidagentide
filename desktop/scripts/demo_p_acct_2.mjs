// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_acct_2.mjs
//
// P-ACCT.2 (ADR-0831): real-browser proof that a second subscription account is one click away while the first
// is signed in, and that a usage limit offers the other account with one click, never switching on its own.
// Against the scripted QA engine (start_qa_fleet.mjs, whose fake agent answers "[usage-limit]" prompts the way
// Anthropic answers an account past its limit, and whose fake `auth-broker login` waits until the demo lands or
// fails it through /api/auth/oauth-code), with two Anthropic OAuth identities seeded into the QA engine's
// isolated vault (work@ active, home@ parked), at a wide and a narrow window, with real input, it proves:
//   1. the signed-in Anthropic card shows "Add another account" on top at its center, and it starts the same
//      sign-in (POST /api/auth/oauth for anthropic); Disconnect says "Disconnect all" when two accounts exist;
//      for 6.5 s after the click (three poll rounds) nothing claims success, no client respawn of omp happens
//      (no /api/config/refresh) and the vault is unchanged; when the second account lands, "Account added",
//      it is the one active row (the others parked losslessly) and the account list shows it without a reload;
//      a failed second add on the connected provider is reported ("sign-in failed");
//   2. a prompt that hits the usage limit before any output gets "Continue on home@example.com" on the
//      no-response card, and the vault is UNCHANGED until the click (work@ still the one active row);
//   3. clicked while another turn runs, the offer switches nothing and says so; once the turn ends, the click
//      makes home@ the one active row (work@ parked, not deleted) and re-sends the prompt that hit the limit;
//   4. a limit hit mid-run (after a tool call and some text) offers the other account under the partial answer;
//   5. the card and the offer pass the spacing audit (auditBoxes, ADR-0633);
//   6. in Lucid Light and Lucid Dark (wide), the offer is on top and passes the spacing audit.
// LUCID_DEMO_SHOTS=<folder> saves stills: acct2-<wide|narrow>-{account-added,limit-offer,offer-while-busy}.png,
// acct2-narrow-midrun-offer.png and acct2-theme-lucid-{light,dark}-limit-offer.png.
//
// Run: QA_AGENT_MODEL=anthropic/claude-sonnet-4-5 bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811 (the fake agent
// then reports an Anthropic model, as omp does), open the URL in a browser with remote debugging, then
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_acct_2.mjs

import { DatabaseSync } from "node:sqlite";
import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const WORK = "email:work@example.com";
const HOME = "email:home@example.com";
const SECOND = "email:second@example.com"; // the account "Add another account" lands

/** The QA engine's isolated vault, with omp's real auth_credentials shape: work@ active, home@ parked by LUCID. */
export function seedVault(vault) {
  const db = new DatabaseSync(vault);
  try {
    db.exec(`CREATE TABLE IF NOT EXISTS auth_credentials (
      id INTEGER PRIMARY KEY AUTOINCREMENT, provider TEXT NOT NULL, credential_type TEXT NOT NULL, data TEXT NOT NULL,
      disabled_cause TEXT DEFAULT NULL, identity_key TEXT DEFAULT NULL,
      created_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)),
      updated_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)))`);
    db.exec("DELETE FROM auth_credentials WHERE provider = 'anthropic'");
    const ins = db.prepare("INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause, identity_key) VALUES ('anthropic', 'oauth', ?, ?, ?)");
    ins.run('{"type":"oauth","access":"qa-work","refresh":"qa-work-r","expires":0}', null, WORK);
    ins.run('{"type":"oauth","access":"qa-home","refresh":"qa-home-r","expires":0}', "lucid:inactive-account", HOME);
  } finally { db.close(); }
}

function vaultCauses(vault) {
  const db = new DatabaseSync(vault, { readOnly: true });
  try {
    const rows = db.prepare("SELECT identity_key, disabled_cause, data FROM auth_credentials WHERE provider = 'anthropic' ORDER BY id").all();
    return Object.fromEntries(rows.map((r) => [r.identity_key, { cause: r.disabled_cause, data: r.data }]));
  } finally { db.close(); }
}

export async function verifyAcct2(page, vault) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  // The sign-in opens its URL in a new tab (window.open in a browser build). Close it and bring LUCID back to the
  // front: a backgrounded headless tab stops answering screenshots and evaluations.
  const onTarget = async (t) => {
    if (t.type() !== "page") return;
    const p = await t.page().catch(() => null);
    if (!p || p === page) return;
    await p.close().catch(() => {});
    await page.bringToFront().catch(() => {});
  };
  page.browser().on("targetcreated", onTarget);
  const cdp = await page.createCDPSession();
  const until = async (read, what, ms = 10_000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v) return v;
      if (Date.now() > end) throw new Error(what);
      await pause(100);
    }
  };
  const token = () => page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = async (path, body) => {
    const t = await token();
    return page.evaluate(async (p, b, tk) => (await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": tk }, body: b ? JSON.stringify(b) : undefined })).json(), path, body ?? null, t);
  };
  const passGates = async () => {
    for (let i = 0; i < 6; i++) {
      const hit = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      }, "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button");
      if (!hit) return;
      await pause(250);
    }
  };
  const center = (sel) => page.$eval(sel, (b) => {
    b.scrollIntoView({ block: "center" });
    const r = b.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, onTop: !!hit && b.contains(hit), text: b.textContent.trim() };
  });
  const fresh = async () => {
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 20000 });
    await passGates();
  };
  const sendPrompt = async (text) => {
    const box = await center("#input");
    await page.mouse.click(box.x, box.y);
    await page.keyboard.type(text);
    await page.keyboard.press("Enter");
  };

  // Stills of each layout, when LUCID_DEMO_SHOTS names a folder: acct2-<layout>-<moment>.png.
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/acct2-${name}.png` }); };
  const results = [];
  try {
    await fresh(); // a page left open across an engine restart holds a dead token
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      seedVault(vault);
      await api("/api/accounts/switch", { providerId: "anthropic", accountId: `oauth:${WORK}` }); // the persisted choice follows the seed
      await fresh();
      // 1. the signed-in card: Add another account on top, Disconnect all, two accounts listed
      if (!(await page.$("#settings .set-nav-it"))) await page.click('.rail-btn[data-rail="settings"]');
      await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 8000 });
      const cats = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs) => bs.map((b) => b.dataset.setCat));
      for (const cat of cats) {
        await page.click(`#settings .set-nav-it[data-set-cat="${cat}"]`);
        await pause(200);
        if (await page.evaluate(() => (document.querySelector('#settings .set-coll[data-sec="providers"]')?.getClientRects().length ?? 0) > 0)) break;
      }
      await page.$eval('#settings .set-coll[data-sec="providers"]', (c) => { if (!c.classList.contains("open")) c.querySelector(".set-coll-h").click(); });
      await page.waitForSelector('details[data-prov-acc="anthropic"]', { timeout: 8000 });
      const addSel = 'details[data-prov-acc="anthropic"] .prov-row [data-oauth="anthropic"]';
      // Settings repaints the section when auth refreshes; open the accordion (again) until the button is laid out.
      await until(() => page.evaluate((sel) => {
        const d = document.querySelector('details[data-prov-acc="anthropic"]');
        if (d && !d.open) d.querySelector("summary").click();
        const b = document.querySelector(sel);
        return !!b && b.getBoundingClientRect().width > 0;
      }, addSel), `${size.name}: the signed-in Anthropic card has no "Add another account" button`);
      await pause(600);
      await until(() => page.evaluate((sel) => { const b = document.querySelector(sel); return !!b && b.getBoundingClientRect().width > 0; }, addSel), `${size.name}: the Anthropic card closed again`);
      const add = await center(addSel);
      assert(add.onTop && /Add another account/.test(add.text), `${size.name}: "Add another account" is missing or covered (${JSON.stringify(add)})`);
      const logout = await page.$eval('details[data-prov-acc="anthropic"] [data-oauth-logout]', (b) => b.textContent.trim());
      assert(logout === "Disconnect all", `${size.name}: with two accounts Disconnect must say "Disconnect all", got "${logout}"`);
      const rows = await page.$$eval('details[data-prov-acc="anthropic"] .acct-row', (rs) => rs.map((r) => ({ active: r.classList.contains("active"), text: r.textContent.replace(/\s+/g, " ").trim() })));
      assert(rows.length === 2 && rows[0].active && /work@example\.com/.test(rows[0].text) && /parked/.test(rows[1].text), `${size.name}: the account list is not work@ active + home@ parked: ${JSON.stringify(rows)}`);
      const spacingCard = await page.evaluate(auditBoxes, 'details[data-prov-acc="anthropic"]', MIN_GAP);
      assert(!spacingCard.length, `${size.name}: provider card spacing: ${spacingCard.slice(0, 4).join("; ")}`);
      // the click starts the same sign-in, for the same provider
      const refreshes = [];
      const onRequest = (r) => { if (r.url().includes("/api/config/refresh")) refreshes.push(r.url()); };
      page.on("request", onRequest);
      const toastText = () => page.$$eval("#toasts .toast", (ts) => ts.map((t) => t.textContent.replace(/\s+/g, " ").trim()).join(" | "));
      try {
        const started = page.waitForRequest((r) => r.url().includes("/api/auth/oauth") && r.method() === "POST", { timeout: 8000 });
        await page.mouse.click(add.x, add.y);
        const req = await started;
        assert(/"anthropic"/.test(req.postData() ?? ""), `${size.name}: "Add another account" did not start the Anthropic sign-in (${req.postData()})`);
        // 1b. review item 1: while the browser sign-in is open nothing has landed, so nothing may claim success,
        // and nothing may restart omp under a running turn. Three poll rounds (the poller checks every 2 s).
        await pause(6500);
        const early = await toastText();
        assert(!/Account added|Connected - models updated/.test(early), `${size.name}: success was reported before the second account landed: ${early}`);
        assert(!refreshes.length, `${size.name}: the click restarted omp from the client (${refreshes.join(", ")})`);
        let v = vaultCauses(vault);
        assert(Object.keys(v).length === 2 && v[WORK].cause === null, `${size.name}: the vault changed before the sign-in finished: ${JSON.stringify(v)}`);
        // The browser sign-in completes: the fake broker writes the second account's row and exits 0, as omp does.
        const sent = await api("/api/auth/oauth-code", { oauthId: "anthropic", code: `land ${SECOND}` });
        assert(sent?.data?.sent, `${size.name}: the fake sign-in could not be completed: ${JSON.stringify(sent)}`);
        await until(async () => /Account added/.test(await toastText()), `${size.name}: no "Account added" once the second account landed (toasts: ${await toastText()})`, 15_000);
        const addedToast = await toastText();
        assert(/second@example\.com is now/.test(addedToast) && !/email:/.test(addedToast), `${size.name}: the landed toast must name the account as the list does: ${addedToast}`);
        await until(async () => !/Finish signing in/.test(await toastText()), `${size.name}: the "Finish signing in" prompt stayed up after the account landed (toasts: ${await toastText()})`, 5000);
        v = vaultCauses(vault);
        assert(v[SECOND]?.cause === null && v[WORK].cause === "lucid:inactive-account" && v[HOME].cause === "lucid:inactive-account" && v[WORK].data.includes("qa-work"), `${size.name}: the landed account is not the one active account (others parked losslessly): ${JSON.stringify(v)}`);
        // The account list repaints from the reloaded snapshot, without a page reload.
        const landedRows = await until(() => page.$$eval('details[data-prov-acc="anthropic"] .acct-row', (rs) => {
          const out = rs.map((r) => ({ active: r.classList.contains("active"), text: r.textContent.replace(/\s+/g, " ").trim() }));
          return out.length === 3 && out.some((r) => r.active && /second@example\.com/.test(r.text)) ? out : null;
        }), `${size.name}: the account list did not show the landed account as active`);
        await page.$eval('details[data-prov-acc="anthropic"]', (d) => d.scrollIntoView({ block: "center" }));
        await shot(`${size.name}-account-added`);
        assert(!refreshes.length, `${size.name}: adding an account restarted omp from the client (${refreshes.join(", ")})`);
        // A failed add on a CONNECTED provider is reported (it used to be swallowed because the provider was active).
        await page.$$eval("#toasts .toast .h button", (bs) => bs.forEach((b) => b.click()));
        await until(() => page.evaluate((sel) => { const d = document.querySelector('details[data-prov-acc="anthropic"]'); if (d && !d.open) d.querySelector("summary").click(); const b = document.querySelector(sel); return !!b && b.getBoundingClientRect().width > 0; }, addSel), `${size.name}: the Anthropic card lost its "Add another account" button`);
        const again = await center(addSel);
        const startedAgain = page.waitForRequest((r) => r.url().includes("/api/auth/oauth") && r.method() === "POST", { timeout: 8000 });
        await page.mouse.click(again.x, again.y);
        await startedAgain;
        await until(async () => (await api("/api/auth/oauth-code", { oauthId: "anthropic", code: "abandon" }))?.data?.sent, `${size.name}: the second sign-in never reached the broker`);
        await until(async () => /sign-in failed/.test(await toastText()), `${size.name}: a failed "Add another account" was not reported (toasts: ${await toastText()})`, 15_000);
        assert(vaultCauses(vault)[SECOND]?.cause === null, `${size.name}: the failed add changed the active account`);
        results.push({ size: size.name, landed: landedRows.find((r) => r.active)?.text });
      } finally { page.off("request", onRequest); }

      // 2. a usage limit before any output: the offer, and nothing switched yet
      seedVault(vault);
      await api("/api/accounts/switch", { providerId: "anthropic", accountId: `oauth:${WORK}` });
      await fresh();
      await sendPrompt("[usage-limit] summarize the README");
      const offerSel = "#thread .msg.assistant .noresp-card [data-noresp-account]";
      await until(() => page.$(offerSel), `${size.name}: the usage-limit turn offered no other account`, 20_000);
      const offer = await center(offerSel);
      assert(offer.onTop && offer.text === "Continue on home@example.com", `${size.name}: the offer button is wrong or covered (${JSON.stringify(offer)})`);
      const why = await page.$eval("#thread .msg.assistant [data-noresp-acct] .noresp-b", (b) => b.textContent);
      assert(/work@example\.com reached its usage limit/.test(why) && /never switches accounts on its own/.test(why), `${size.name}: the offer does not say what happened: ${why}`);
      let v = vaultCauses(vault);
      assert(v[WORK].cause === null && v[HOME].cause === "lucid:inactive-account", `${size.name}: the vault changed BEFORE the click: ${JSON.stringify(v)}`);
      const spacingOffer = await page.evaluate(() => {
        document.getElementById("demoOffer")?.removeAttribute("id");
        const c = [...document.querySelectorAll("#thread .noresp-card")].pop();
        if (c) c.id = "demoOffer";
      }).then(() => page.evaluate(auditBoxes, "#demoOffer", MIN_GAP));
      assert(!spacingOffer.length, `${size.name}: offer card spacing: ${spacingOffer.slice(0, 4).join("; ")}`);
      await shot(`${size.name}-limit-offer`);
      // 3a. review item 6: while another turn runs, the offer switches nothing (the switch restarts omp under it),
      // and says so; once the turn ends it re-sends the prompt that HIT the limit, not the later one.
      // A short named script: in script mode an unnamed prompt falls to the 53 s release-notes default.
      await sendPrompt("[slow 5s] [script commit-draft] check the build");
      await until(() => page.$("#send.stop"), `${size.name}: the second turn did not start`);
      const busy = await center(offerSel);
      assert(busy.onTop, `${size.name}: the offer is covered while a turn runs (${JSON.stringify(busy)})`);
      await page.mouse.click(busy.x, busy.y);
      await until(async () => /A turn is still running/.test(await page.$$eval("#toasts .toast", (ts) => ts.map((t) => t.textContent).join(" "))), `${size.name}: clicking the offer during a turn said nothing`);
      v = vaultCauses(vault);
      assert(v[WORK].cause === null && v[HOME].cause === "lucid:inactive-account", `${size.name}: the offer switched accounts under a running turn: ${JSON.stringify(v)}`);
      await shot(`${size.name}-offer-while-busy`);
      await until(async () => !(await page.$("#send.stop")), `${size.name}: the second turn never ended`, 20_000);
      // 3. one click: home@ is the one active row, work@ parked (not deleted), the same prompt goes again
      const usersBefore = await page.$$eval("#thread .msg.user", (u) => u.length);
      const idle = await center(offerSel);
      await page.mouse.click(idle.x, idle.y);
      v = await until(() => { const c = vaultCauses(vault); return c[HOME]?.cause === null ? c : null; }, `${size.name}: the click did not make home@ the active account`);
      assert(v[WORK]?.cause === "lucid:inactive-account" && v[WORK].data.includes("qa-work"), `${size.name}: work@ was not parked losslessly: ${JSON.stringify(v)}`);
      await until(async () => (await page.$$eval("#thread .msg.user", (u) => u.length)) > usersBefore, `${size.name}: the prompt was not re-sent after the switch`, 20_000);
      const resent = await page.$$eval("#thread .msg.user", (u) => u[u.length - 1].textContent);
      assert(/\[usage-limit\] summarize the README/.test(resent), `${size.name}: the re-sent prompt is not the same prompt: ${resent}`);
      results.push({ size: size.name, add: add.text, offer: offer.text, after: { work: v[WORK].cause, home: v[HOME].cause } });
    }
    // 4. a limit mid-run: the offer sits under the partial answer
    seedVault(vault);
    await api("/api/accounts/switch", { providerId: "anthropic", accountId: `oauth:${WORK}` });
    await fresh();
    await sendPrompt("[usage-limit-after] change the README");
    const midSel = "#thread .msg.assistant:last-child .noresp-card [data-noresp-account]";
    await until(() => page.$(midSel), "a mid-run usage limit offered no other account under the partial answer", 20_000);
    const mid = await page.$eval("#thread .msg.assistant:last-child", (m) => ({ head: m.querySelector(".noresp-card .noresp-h")?.textContent.trim(), partial: m.textContent.includes("Reading the README before the change."), button: m.querySelector("[data-noresp-account]").textContent.trim() }));
    assert(mid.head === "Usage limit reached" && mid.partial && mid.button === "Continue on home@example.com", `the mid-run offer is wrong: ${JSON.stringify(mid)}`);
    const v = vaultCauses(vault);
    assert(v[WORK].cause === null && v[HOME].cause === "lucid:inactive-account", `the vault changed on a mid-run limit without a click: ${JSON.stringify(v)}`);
    await page.$eval("#thread .msg.assistant:last-child", (m) => m.scrollIntoView({ block: "end" }));
    await shot("narrow-midrun-offer");
    results.push({ midRun: mid });
    // 6. light and dark: the offer card, on top and evenly spaced, after the theme is set the way Settings sets it.
    for (const theme of ["lucid-light", "lucid-dark"]) {
      await api("/api/settings", { theme });
      await page.evaluate((t) => localStorage.setItem("lucid.theme", t), theme);
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[0].width, height: SIZES[0].height, deviceScaleFactor: 1, mobile: false });
      seedVault(vault);
      await api("/api/accounts/switch", { providerId: "anthropic", accountId: `oauth:${WORK}` });
      await fresh();
      await until(() => page.evaluate((t) => document.documentElement.dataset.theme === t, theme), `the ${theme} theme did not apply`, 15_000);
      await sendPrompt("[usage-limit] summarize the README");
      const themedSel = "#thread .msg.assistant:last-child .noresp-card [data-noresp-account]";
      await until(() => page.$(themedSel), `${theme}: the usage-limit turn offered no other account`, 20_000);
      const themed = await center(themedSel);
      assert(themed.onTop && themed.text === "Continue on home@example.com", `${theme}: the offer button is wrong or covered (${JSON.stringify(themed)})`);
      await page.evaluate(() => {
        document.getElementById("demoOffer")?.removeAttribute("id");
        const c = [...document.querySelectorAll("#thread .noresp-card")].pop();
        if (c) c.id = "demoOffer";
      });
      const spacingThemed = await page.evaluate(auditBoxes, "#demoOffer", MIN_GAP);
      assert(!spacingThemed.length, `${theme}: offer card spacing: ${spacingThemed.slice(0, 4).join("; ")}`);
      await shot(`theme-${theme}-limit-offer`);
      results.push({ theme, offer: themed.text });
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
  } finally {
    page.off("pageerror", onError);
    page.browser().off("targetcreated", onTarget);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_acct_2.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const agentDir = join(tmpdir(), `lucid-qa-fleet-${new URL(url).port}`, "home", ".omp", "agent");
  mkdirSync(agentDir, { recursive: true });
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyAcct2(page, join(agentDir, "agent.db")), null, 2));
    console.log("P-ACCT.2 passed: a second account is one click away while signed in, and the add reports success only when it lands (failure too, no omp respawn at the click); a usage limit offers the other account with one click, never switches on its own or under a running turn; the switch parks the old account losslessly and re-sends the prompt that hit the limit.");
  } finally { await browser.disconnect(); }
}
