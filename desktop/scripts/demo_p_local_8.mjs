// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_local_8.mjs
//
// P-LOCAL.8: real-browser proof that the Private AI Platform's model endpoint files land in Settings > Local
// Providers, and that the add form's Context window field is filled by Discover. With a temp HOME holding
// ~/.omp/model_endpoints/ (one valid lucid-model-endpoint v1 file naming a vault entry, one malformed file, one
// carrying a credential-like key), for every Ask Lucid dock mode (right, bottom, floating) at 1440x900 and 940x600:
//   1. the valid file shows exactly one row with its name, base URL, model ids, context window and vault key status;
//   2. the two bad files add no row, the card names them as skipped, and the page throws nothing;
//   3. Add is the topmost element at its own center (document.elementFromPoint) and a real click saves a provider
//      whose vaultRef is the file's credential NAME (read back from GET /api/local-providers), then shows "added";
//   4. the add form has a Context window field (#lpCtx) and Discover fills it from a fake /models answer's
//      max_model_len (the smallest one, 32768);
//   5. auditBoxes (demo_p_spacing_1.mjs) finds no spacing problem on the Local Providers card.
// It also fetches the served /app.js and checks it carries `/api/model-endpoints` and `lp-row-wrap`.
//
// Self-contained (default): boots its own isolated QA engine (start_qa_fleet.mjs, temp HOME and data root) from
// LUCID_DEMO_REPO (default: this checkout) on LUCID_DEMO_PORT (7831), seeds the endpoint files into that temp
// HOME, launches Chrome or Edge on LUCID_DEMO_CDP_PORT (9341) with a fresh temp profile, and in `finally` stops
// only the engine and browser it started. Build the renderer first (`cd desktop && bun run build-renderer`).
//   node desktop/scripts/demo_p_local_8.mjs        (node, like the other puppeteer demos; the engine itself runs on bun)
//   LUCID_DEMO_REPO=<baseline checkout> LUCID_DEMO_OUT=<dir> node desktop/scripts/demo_p_local_8.mjs   (expected to fail)
// Attach mode: LUCID_DEMO_URL=http://127.0.0.1:<port>/ plus LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> (or
// LUCID_DEMO_CDP_URL=ws://...) and LUCID_DEMO_HOME=<that engine's temp HOME> to seed the files; never a user session.
// Other env: LUCID_DEMO_BROWSER (browser executable), LUCID_DEMO_OUT (result dir; default ../qa-out/Local8Ship),
// LUCID_DEMO_EXTRA=1 (afterwards also P-SPACING.1 with Ask Lucid closed and docked right, and P-ASKLUCID.EDGE1).
// Docked, Settings must not overlap Ask Lucid. Floating, he is moved aside the way a user would (drag, shorten,
// minimize) and every move is recorded as finding F-ASKFLOAT-SETTINGS in result.json. First-run gates are not under
// test: one a real click does not dismiss within 3 s is pressed through the DOM and logged.
// Writes <out>/result.json and one screenshot per case; exits 1 on any failure.

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const SIZES = [{ name: "1440x900", width: 1440, height: 900 }, { name: "940x600", width: 940, height: 600 }];
const MODES = ["Dock right", "Dock bottom", "Float"];
const CRED = "QA_DGX_LLM_KEY";
const GOOD_ID = "qa-dgx";
const FAKE_MODELS = [{ id: "qa-llama-70b", object: "model", max_model_len: 131072 }, { id: "qa-coder-32b", object: "model", max_model_len: 32768 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const CARD = '#settings .set-body .set-coll[data-sec="localProviders"]';
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

/** A tiny OpenAI-shaped /models server standing in for a vLLM box. */
export function startFakeModels() {
  const server = createServer((req, res) => {
    if (req.method === "GET" && /\/v1\/models\/?$/.test(req.url ?? "")) {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ object: "list", data: FAKE_MODELS }));
      return;
    }
    res.writeHead(404); res.end();
  });
  return new Promise((ok) => server.listen(0, "127.0.0.1", () => ok({ server, baseUrl: `http://127.0.0.1:${server.address().port}/v1` })));
}

/** Write the three fixture files into <home>/.omp/model_endpoints. No secret value is ever written. */
export function seedEndpointFiles(home, baseUrl) {
  const dir = join(home, ".omp", "model_endpoints");
  mkdirSync(dir, { recursive: true });
  const good = {
    kind: "lucid-model-endpoint", version: 1, id: GOOD_ID, label: "QA DGX vLLM", engine: "vllm", baseUrl, zone: "internal",
    auth: { kind: "bearer", credentialName: CRED },
    models: [{ id: "qa-llama-70b", contextWindow: 131072 }, { id: "qa-coder-32b", contextWindow: 32768 }],
    source: "dgx-loader 1.4.0", exportedAt: Date.now(),
  };
  writeFileSync(join(dir, `${GOOD_ID}.json`), JSON.stringify(good, null, 2));
  writeFileSync(join(dir, "qa-broken.json"), "{ this is not json");
  // A credential-like key anywhere but auth.credentialName refuses the whole document. The value is a placeholder.
  writeFileSync(join(dir, "qa-leak.json"), JSON.stringify({ ...good, id: "qa-leak", label: "QA Leak Endpoint", baseUrl: "http://127.0.0.1:9/v1", apiKey: "placeholder-not-a-secret" }));
  return dir;
}

export async function verifyLocal8(page, url, fakeBaseUrl, shotDir, extra = false) {
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const results = [];
  // A page call that does not answer in `ms` fails with the step's name instead of stalling for protocolTimeout.
  const guard = (label, p, ms = 60_000) => {
    let timer;
    return Promise.race([p, new Promise((_, no) => { timer = setTimeout(() => no(new Error(`${label}: the page did not answer within ${ms / 1000} s (main thread blocked?)`)), ms); })]).finally(() => clearTimeout(timer));
  };
  // Every page call below is guarded, so a stall names its call and the case moves on.
  for (const name of ["evaluate", "$eval", "$$eval", "$", "click"]) {
    const orig = page[name].bind(page);
    page[name] = (...args) => guard(`page.${name}(${typeof args[0] === "string" ? args[0].slice(0, 60) : "fn"})`, orig(...args));
  }
  const until = async (read, what, ms = 15_000) => {
    for (const end = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 5; n++) {
      const t = await guard("find a first-run gate", page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y, what: `${g.id || g.className} "${(g.textContent ?? "").trim().slice(0, 30)}"` }; }
        return null;
      }, GATES));
      if (!t) { idle++; await pause(200); continue; }
      idle = 0;
      await guard("click a first-run gate", page.mouse.click(t.x, t.y));
      // Gates are not under test. If the real click has not taken within 3 s, say so and press it through the DOM.
      const gateUp = () => page.evaluate((x, y, s) => !!document.elementFromPoint(x, y)?.closest(s), t.x, t.y, GATES);
      let still = true;
      for (const end = Date.now() + 3000; still && Date.now() < end;) { await pause(250); still = await gateUp(); }
      console.log(`    gate: ${t.what}${still ? " (mouse click did not take; DOM click)" : ""}`);
      if (still) { await page.evaluate((x, y, s) => document.elementFromPoint(x, y)?.closest(s)?.click(), t.x, t.y, GATES); await pause(300); }
    }
  };
  // Engine API straight from this process (not through the page), so a busy page cannot stall the bookkeeping.
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(url, { signal: AbortSignal.timeout(30_000) })).text())?.[1] ?? "";
  assert(token, `no lucid-token in ${url}`);
  const api = async (path, body) => {
    const r = await fetch(new URL(path, url), { ...(body === undefined ? {} : { method: "POST", body: JSON.stringify(body) }), headers: { "x-lucid-token": token, "content-type": "application/json" }, signal: AbortSignal.timeout(20_000) });
    return r.json().catch(() => null);
  };
  const providers = async () => (await api("/api/local-providers"))?.data?.providers ?? [];
  // Per-step timing, logged as it happens so a stall names its step.
  let caseStart = 0, steps = [];
  const mark = (label) => { const ms = Date.now() - caseStart; steps.push({ label, ms }); console.log(`  [${String(ms).padStart(6)} ms] ${label}`); };
  page.on("dialog", (d) => { errors.push(`dialog: ${d.type()} ${d.message()}`); void (d.type() === "beforeunload" ? d.accept() : d.dismiss()).catch(() => {}); });
  await page.bringToFront(); // a background tab is throttled
  console.log(`first load: waiting for the app (${url})`);
  const firstLoad = Date.now();
  await page.waitForSelector("#input", { timeout: 600_000 }).catch(() => { throw new Error(`the app never rendered #input at ${url} within 600 s`); });
  console.log(`first load: #input after ${Date.now() - firstLoad} ms`);
  // The first VISIBLE match (a selector can also match a hidden copy, e.g. a collapsed card or a template).
  const center = (sel, scroll = true) => page.evaluate((s, sc) => {
    const n = [...document.querySelectorAll(s)].find((e) => e.getClientRects().length > 0 && e.getBoundingClientRect().width > 0);
    if (!n) return null;
    if (sc) n.scrollIntoView({ block: "center" });
    const r = n.getBoundingClientRect();
    if (!r.width || !r.height) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) return { x, y, hit: false, by: `off-screen (center ${Math.round(x)},${Math.round(y)} in ${innerWidth}x${innerHeight})` };
    const hit = document.elementFromPoint(x, y);
    return { x, y, hit: !!hit && n.contains(hit), by: hit ? `${hit.tagName}.${[...hit.classList].join(".")}` : "nothing" };
  }, sel, scroll);

  // A minimized Ask Lucid (the float fallback) is restored from his pill, so the next case starts from a shown panel.
  const restoreAld = async () => {
    const p = await center(".ald-pill", false);
    if (!p?.hit) return;
    await page.mouse.click(p.x, p.y);
    await pause(500);
    console.log("    Ask Lucid restored from his pill");
  };

  // The card hydrates by replacing itself (fillSec), which can land it collapsed again: open it until the add
  // button row has a box. Opening a card is not under test, so the header is pressed through the DOM.
  const openCard = async (id) => {
    await until(async () => {
      const st = await page.evaluate((s) => {
        const c = document.querySelector(s);
        if (!c) return "gone";
        if ((c.querySelector(".lp-add-h")?.getBoundingClientRect().height ?? 0) > 0) return "open";
        if (!c.classList.contains("open")) c.querySelector(":scope > .set-coll-h")?.click();
        return "opening";
      }, CARD);
      if (st !== "open") await pause(300);
      return st === "open";
    }, `${id}: the Local Providers card never opened`);
    await pause(300);
  };

  for (const size of SIZES) {
    for (const mode of MODES) {
      const id = `${mode.replace(/\s+/g, "-").toLowerCase()}@${size.name}`;
      const entry = { case: id, ok: false };
      results.push(entry);
      errors.length = 0;
      caseStart = Date.now(); steps = []; entry.steps = steps;
      console.log(`case ${id}`);
      try {
        // A clean slate: no provider from an earlier case, so the row offers Add again.
        for (const p of await providers()) await api("/api/local-providers/delete", { id: p.id });
        mark("providers cleared");
        await page.setViewport({ width: size.width, height: size.height });
        await page.reload({ waitUntil: "domcontentloaded", timeout: 600_000 });
        mark("reloaded (domcontentloaded)");
        await page.waitForSelector("#input", { timeout: 300_000 }).catch(() => { throw new Error(`${id}: #input never rendered after reload (300 s)`); });
        mark("#input rendered");
        // A page whose main thread never answers would otherwise stall every later call for protocolTimeout.
        const alive = await Promise.race([page.evaluate(() => true), pause(90_000).then(() => false)]);
        assert(alive, `${id}: the page's main thread did not answer a trivial evaluate within 90 s`);
        mark("page answers evaluate");
        await clearGates();
        mark("first-run gates cleared");

        // Ask Lucid open, in this dock mode.
        const aldOpen = () => guard("is Ask Lucid open", page.evaluate(() => [...document.querySelectorAll(".ald")].some((d) => !d.hidden && getComputedStyle(d).display !== "none" && d.getBoundingClientRect().width > 0)));
        const wasOpen = await aldOpen();
        mark(`Ask Lucid was ${wasOpen ? "open" : "closed"}`);
        if (!wasOpen) {
          await page.waitForSelector("#tbAskLucid", { visible: true, timeout: 20_000 }).catch(() => { throw new Error(`${id}: no visible #tbAskLucid (Ask Lucid toolbar button) in this build`); });
          const tb = await guard("locate #tbAskLucid", center("#tbAskLucid"));
          assert(tb?.hit, `${id}: #tbAskLucid is covered (${tb?.by})`);
          await guard("click #tbAskLucid", page.mouse.click(tb.x, tb.y));
          mark("clicked #tbAskLucid");
        }
        await until(aldOpen, `${id}: Ask Lucid did not open`);
        await pause(600); // it animates in
        mark("Ask Lucid open");
        await page.waitForSelector(`.ald .ald-tool[aria-label="${mode}"]`, { visible: true, timeout: 10_000 }).catch(() => { throw new Error(`${id}: no "${mode}" button on Ask Lucid`); });
        const modeBtn = await until(() => center(`.ald .ald-tool[aria-label="${mode}"]`), `${id}: the "${mode}" button has no box`);
        assert(modeBtn.hit, `${id}: the "${mode}" button is covered (${modeBtn.by})`);
        await page.mouse.click(modeBtn.x, modeBtn.y);
        await pause(450);
        mark(`Ask Lucid ${mode}`);
        entry.askLucid = await page.evaluate(() => [...document.querySelectorAll(".ald [aria-pressed=\"true\"].ald-tool")].find((b) => b.getClientRects().length > 0)?.getAttribute("aria-label") ?? null);
        assert(entry.askLucid === mode, `${id}: Ask Lucid is in "${entry.askLucid}", not "${mode}"`);

        // Settings > Local Providers, card open.
        await clearGates();
        await page.waitForSelector('.rail-btn[data-rail="settings"]', { visible: true, timeout: 10_000 }).catch(() => { throw new Error(`${id}: no visible Settings rail button`); });
        const rail = await center('.rail-btn[data-rail="settings"]');
        assert(rail?.hit, `${id}: the Settings rail button is covered (${rail?.by})`);
        await page.mouse.click(rail.x, rail.y);
        await page.waitForSelector("#settings .set-nav-it[data-set-cat]", { visible: true, timeout: 15_000 }).catch(() => { throw new Error(`${id}: Settings did not open (no #settings .set-nav-it)`); });
        mark("Settings open");
        const cats = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs) => bs.map((b) => b.dataset.setCat));
        const cardShown = () => page.evaluate((s) => { const c = document.querySelector(s); return !!c && c.getClientRects().length > 0; }, CARD);
        let found = false;
        for (const cat of cats.filter((c) => c !== "overview")) { // the Overview only has a summary tile
          await page.click(`#settings .set-nav-it[data-set-cat="${cat}"]`);
          await pause(300);
          if (await cardShown()) { found = true; entry.category = cat; break; }
        }
        assert(found, `${id}: no visible Local Providers card in any Settings category`);
        await openCard(id);
        mark(`Local Providers card open (category ${entry.category})`);

        // 1 + 2: exactly one endpoint row, the right content, the bad files only named as skipped.
        const view = await page.$eval(CARD, (c) => ({
          rows: [...c.querySelectorAll(".lp-row-wrap[data-me-id]")].map((r) => ({ id: r.dataset.meId, name: r.querySelector(".lp-name")?.textContent?.trim() ?? "", sub: r.querySelector(".lp-sub")?.textContent?.trim() ?? "", pill: r.querySelector(".lp-pill")?.textContent?.trim() ?? "", add: !!r.querySelector("[data-me-add]") })),
          text: c.textContent ?? "",
        }));
        entry.rows = view.rows.map((r) => r.id);
        assert(view.rows.length === 1 && view.rows[0].id === GOOD_ID, `${id}: expected one endpoint row (${GOOD_ID}), got ${JSON.stringify(entry.rows)}`);
        const row = view.rows[0];
        assert(row.name.includes("QA DGX vLLM"), `${id}: row name is "${row.name}"`);
        assert(row.sub.includes(fakeBaseUrl), `${id}: row does not show the base URL (${row.sub})`);
        assert(row.sub.includes("qa-llama-70b") && row.sub.includes("qa-coder-32b"), `${id}: row does not list the models (${row.sub})`);
        assert(row.sub.includes("32,768") && row.sub.includes("131,072"), `${id}: row does not show the context window (${row.sub})`);
        assert(row.pill.includes(CRED), `${id}: row does not show the vault key status for ${CRED} ("${row.pill}")`);
        assert(row.add, `${id}: the row offers no Add button`);
        assert(!view.text.includes("QA Leak Endpoint"), `${id}: the credential-carrying file rendered`);
        assert(/Skipped 2 endpoint files/.test(view.text) && view.text.includes("qa-broken.json") && view.text.includes("qa-leak.json"), `${id}: the card does not name both skipped files`);
        assert(/credential-like/.test(view.text), `${id}: the credential-like refusal reason is not shown`);
        entry.row = row;
        mark("endpoint row and skipped files checked");

        // 4 (form part): the Context window field exists.
        await page.$eval(`${CARD} .lp-add`, (a) => a.classList.add("open"));
        await pause(250);
        assert(await page.$(`${CARD} #lpCtx`), `${id}: the add form has no Context window field (#lpCtx)`);

        // 5: spacing audit of the card, a viewport at a time.
        const parts = await page.$eval(CARD, (c) => Math.max(1, Math.ceil(c.getBoundingClientRect().height / (document.querySelector("#settings .set-body").clientHeight * 0.8))));
        const problems = [];
        for (let s = 0; s < parts; s++) {
          await page.$eval("#settings .set-body", (b, s, sel) => { const c = document.querySelector(sel); if (c) b.scrollTop += c.getBoundingClientRect().top - b.getBoundingClientRect().top + s * b.clientHeight * 0.8 - 8; }, s, CARD);
          await pause(120);
          problems.push(...await page.evaluate(auditBoxes, CARD, MIN_GAP));
        }
        entry.auditBoxes = [...new Set(problems)];
        assert(entry.auditBoxes.length === 0, `${id}: auditBoxes: ${entry.auditBoxes.join("; ")}`);
        mark(`auditBoxes clean (${parts} part${parts === 1 ? "" : "s"})`);
        // Light theme: the same attribute applyTheme() paints for lucid-light; screenshot it and check the endpoint
        // row's name and sub line are not painted in their own background colour. Restored right after.
        const startTheme = await page.evaluate(() => document.documentElement.dataset.theme ?? "");
        await page.evaluate(() => { document.documentElement.dataset.theme = "lucid-light"; });
        await pause(200);
        await page.$eval(`${CARD} .lp-row-wrap[data-me-id="${GOOD_ID}"]`, (r) => r.scrollIntoView({ block: "center" }));
        if (shotDir) await page.screenshot({ path: join(shotDir, `${id.replace(/[^a-z0-9@.-]/gi, "_")}-light.png`) }).catch(() => {});
        entry.light = await page.$eval(`${CARD} .lp-row-wrap[data-me-id="${GOOD_ID}"]`, (r) => {
          const bg = (n) => { for (let a = n; a; a = a.parentElement) { const c = getComputedStyle(a).backgroundColor; if (!/rgba\(\d+, \d+, \d+, 0\)|transparent/.test(c)) return c; } return "rgb(255, 255, 255)"; };
          return [".lp-name", ".lp-sub"].map((s) => { const n = r.querySelector(s); return { sel: s, color: getComputedStyle(n).color, bg: bg(n) }; });
        });
        await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, startTheme);
        assert(entry.light.every((x) => x.color !== x.bg), `${id}: light theme text matches its background ${JSON.stringify(entry.light)}`);
        mark("light theme checked");

        // Docked, Settings must give way to Ask Lucid entirely (they may not overlap). Floating, Ask Lucid is a window
        // the user moves: if it sits on a control under test, drag it aside by its header the way a person would,
        // and record that it had to be moved.
        if (mode !== "Float") {
          entry.settingsClear = await page.evaluate(() => {
            const s = document.querySelector("#settings").getBoundingClientRect();
            const d = [...document.querySelectorAll(".ald")].find((n) => n.getBoundingClientRect().width > 0)?.getBoundingClientRect();
            if (!d) return true;
            return s.right <= d.left + 1 || s.bottom <= d.top + 1 || s.left >= d.right - 1 || s.top >= d.bottom - 1;
          });
          assert(entry.settingsClear, `${id}: Settings and the docked Ask Lucid overlap`);
        }
        // Returns false when the control under test was never under the float (then the caller may scroll it).
        const unfloat = async (sel, what) => {
          if (mode !== "Float") return false;
          await page.evaluate((s) => [...document.querySelectorAll(s)].find((e) => e.getClientRects().length > 0)?.scrollIntoView({ block: "center" }), sel);
          for (let attempt = 0; attempt < 4; attempt++) {
            const g = await page.evaluate((s) => {
              const t = [...document.querySelectorAll(s)].find((e) => e.getClientRects().length > 0);
              const d = [...document.querySelectorAll(".ald")].find((n) => n.getBoundingClientRect().width > 0);
              const h = d?.querySelector(".ald-head");
              if (!t || !d || !h) return null;
              const tr = t.getBoundingClientRect(), dr = d.getBoundingClientRect(), hr = h.getBoundingClientRect();
              const over = !(tr.right <= dr.left || tr.left >= dr.right || tr.bottom <= dr.top || tr.top >= dr.bottom);
              if (!over) return { over };
              const vw = innerWidth, vh = innerHeight, top = 44, pad = 8;
              const grab = { x: hr.left + 60, y: hr.top + hr.height / 2 };
              // Beside the control when the window has room for him there.
              if (tr.left - pad >= dr.width) return { over, ...grab, dx: tr.left - pad - dr.right, dy: 0 };
              if (vw - tr.right - pad >= dr.width) return { over, ...grab, dx: tr.right + pad - dr.left, dy: 0 };
              // Else flush to the bottom (or top) edge, and scroll the control into the band he leaves free.
              const scroller = (() => { for (let a = t.parentElement; a; a = a.parentElement) { const o = getComputedStyle(a).overflowY; if ((o === "auto" || o === "scroll") && a.scrollHeight > a.clientHeight) return a; } return null; })();
              // The band must also lie inside the scroll container's visible part, or the control is clipped there.
              const sr = scroller?.getBoundingClientRect();
              const vTop = Math.max(top, sr?.top ?? top), vBot = Math.min(vh, sr?.bottom ?? vh);
              const room = vh - vTop - tr.height - 3 * pad; // the tallest he can be (flush to the bottom) and still leave the control a band
              if (dr.height > room) {
                // Too tall to leave any band (a short window): make him shorter by his bottom edge, like a person would.
                const s = d.querySelector(".ald-rz-s")?.getBoundingClientRect();
                if (s && s.width > 0) return { over, x: s.left + s.width / 2, y: s.top + s.height / 2, dx: 0, dy: -(dr.height - Math.max(room, 0)), resize: true };
              }
              const toBottom = vh - dr.height - vTop >= tr.height + 2 * pad;
              const band = toBottom ? { from: vTop, to: Math.min(vBot, vh - dr.height) } : { from: Math.max(vTop, top + dr.height), to: vBot };
              const dy = toBottom ? vh - 2 - dr.bottom : top - dr.top;
              if (scroller) scroller.scrollTop += tr.top + tr.height / 2 - (band.from + band.to) / 2;
              return { over, ...grab, dx: 0, dy };
            }, sel);
            if (!g?.over) return attempt > 0;
            await page.mouse.move(g.x, g.y);
            await page.mouse.down();
            for (let i = 1; i <= 10; i++) await page.mouse.move(g.x + (g.dx * i) / 10, g.y + (g.dy * i) / 10);
            await page.mouse.up();
            await pause(350);
            if (attempt === 0) (entry.floatMoved ??= []).push(what);
            const after = await page.evaluate(() => { const d = [...document.querySelectorAll(".ald")].find((n) => n.getBoundingClientRect().width > 0)?.getBoundingClientRect(); return d ? [Math.round(d.left), Math.round(d.top), Math.round(d.width), Math.round(d.height)] : null; });
            (entry.floatAttempts ??= []).push({ control: what, attempt: attempt + 1, action: g.resize ? "shorter by the bottom edge" : "dragged by the header", dx: Math.round(g.dx), dy: Math.round(g.dy), floatAfter: after });
            mark(`floating Ask Lucid ${g.resize ? "made shorter" : "dragged"} off ${what} (attempt ${attempt + 1}, now ${JSON.stringify(after)})`);
          }
          // Still on top of the control at this window size: the user's way out is his own Minimize button.
          const stillOver = await page.evaluate((s) => {
            const t = [...document.querySelectorAll(s)].find((e) => e.getClientRects().length > 0)?.getBoundingClientRect();
            const d = [...document.querySelectorAll(".ald")].find((n) => n.getBoundingClientRect().width > 0)?.getBoundingClientRect();
            return !!t && !!d && !(t.right <= d.left || t.left >= d.right || t.bottom <= d.top || t.top >= d.bottom);
          }, sel);
          if (stillOver) {
            const min = await center('.ald .ald-tool[aria-label="Minimize"]', false);
            assert(min?.hit, `${id}: the floating Ask Lucid covers ${what} and its Minimize button is not reachable (${min?.by})`);
            await page.mouse.click(min.x, min.y);
            await pause(400);
            entry.floatAttempts.push({ control: what, action: "minimized with its own Minimize button" });
            mark(`floating Ask Lucid still covered ${what}; minimized it`);
          }
          return !stillOver; // minimized: nothing covers the page, so the caller may scroll the control into view again
        };

        // 3: Add is topmost at its center; a real click saves the provider with vaultRef = the vault NAME.
        await clearGates();
        const addMoved = await unfloat(`${CARD} .lp-row-wrap[data-me-id="${GOOD_ID}"] [data-me-add]`, "Add");
        const add = await center(`${CARD} .lp-row-wrap[data-me-id="${GOOD_ID}"] [data-me-add]`, !addMoved);
        assert(add, `${id}: Add is not visible`);
        entry.addHit = add.hit;
        assert(add.hit, `${id}: elementFromPoint at Add hits ${add.by}`);
        await page.mouse.click(add.x, add.y);
        const saved = await until(async () => (await providers()).find((p) => p.baseUrl === fakeBaseUrl), `${id}: Add saved no provider`);
        entry.saved = { name: saved.name, authKind: saved.authKind, vaultRef: saved.vaultRef ?? null, models: saved.models.map((m) => `${m.id}:${m.contextWindow ?? "-"}`), enclave: saved.enclave === true };
        assert(saved.vaultRef === CRED, `${id}: saved vaultRef is ${saved.vaultRef}, not ${CRED}`);
        assert(saved.authKind === "bearer", `${id}: saved authKind is ${saved.authKind}`);
        await until(() => page.$eval(CARD, (c, gid) => [...c.querySelectorAll(`.lp-row-wrap[data-me-id="${gid}"] .lp-pill`)].some((p) => p.textContent.trim() === "added"), GOOD_ID).catch(() => false), `${id}: the row did not turn to "added"`);
        mark(`Add saved vaultRef=${saved.vaultRef}`);

        // 4: Discover fills the Context window from max_model_len (the smallest window, for every model).
        await openCard(id); // the card re-renders after Add
        await page.$eval(`${CARD} .lp-add`, (a) => a.classList.add("open"));
        await pause(250);
        await page.$eval(`${CARD} #lpBaseUrl`, (el, v) => { el.value = v; el.dispatchEvent(new Event("input", { bubbles: true })); }, fakeBaseUrl);
        await page.$eval(`${CARD} #lpCtx`, (el) => { el.value = ""; });
        await clearGates();
        const discMoved = await unfloat(`${CARD} [data-lp-discover-form]`, "Discover");
        const disc = await center(`${CARD} [data-lp-discover-form]`, !discMoved);
        assert(disc?.hit, `${id}: Discover is covered (${disc?.by})`);
        await page.mouse.click(disc.x, disc.y);
        entry.discoveredCtx = await until(() => page.$eval(`${CARD} #lpCtx`, (el) => el.value).then((v) => v || null), `${id}: Discover did not fill the Context window`);
        assert(entry.discoveredCtx === "32768", `${id}: Context window is ${entry.discoveredCtx}, expected 32768`);
        entry.discoveredModels = await page.$eval(`${CARD} #lpModels`, (el) => el.value);
        assert(entry.discoveredModels.includes("qa-llama-70b") && entry.discoveredModels.includes("qa-coder-32b"), `${id}: Discover did not fill the model ids`);
        mark(`Discover filled Context window ${entry.discoveredCtx}`);

        assert(errors.length === 0, `${id}: page errors: ${errors.join(" | ")}`);
        entry.ok = true;
      } catch (e) {
        entry.error = String(e?.message ?? e);
        mark(`FAILED: ${entry.error}`);
      } finally {
        entry.pageErrors = [...errors];
        entry.ms = Date.now() - caseStart;
        const capped = (p) => Promise.race([p, pause(20_000)]).catch(() => {}); // a stuck page must not stall cleanup
        if (shotDir) await capped(page.screenshot({ path: join(shotDir, `${id.replace(/[^a-z0-9@.-]/gi, "_")}.png`) }));
        await capped(page.keyboard.press("Escape"));
        await capped(restoreAld());
      }
    }
  }
  for (const p of await providers().catch(() => [])) await api("/api/local-providers/delete", { id: p.id }).catch(() => {});
  if (!extra) return results;

  // LUCID_DEMO_EXTRA=1: the neighbouring demos whose surface this touches, on the same page and engine.
  // P-SPACING.1 audits every Settings card in both Settings layouts (Ask Lucid closed, then docked right, since a
  // docked Ask Lucid now narrows Settings); P-ASKLUCID.EDGE1 re-proves the dock's edge and fly-out rules.
  const runExtra = async (name, fn) => {
    const r = { case: name, ok: false };
    results.push(r);
    caseStart = Date.now(); steps = []; r.steps = steps;
    console.log(`case ${name}`);
    try {
      await page.setViewport({ width: 1440, height: 900 });
      await page.reload({ waitUntil: "domcontentloaded", timeout: 600_000 });
      await page.waitForSelector("#input", { timeout: 300_000 });
      await clearGates();
      await restoreAld();
      // Back to the default dock (right) whenever he is shown, so no layout carries over from the float case.
      const right = await center('.ald .ald-tool[aria-label="Dock right"]', false);
      if (right?.hit) { await page.mouse.click(right.x, right.y); await pause(500); }
      mark("ready");
      r.result = await fn();
      if (r.result?.problems) assert(r.result.problems.length === 0, `${name}: ${r.result.problems.length} problems: ${r.result.problems.slice(0, 8).join(" | ")}`);
      r.ok = true;
    } catch (e) {
      r.error = String(e?.message ?? e);
      mark(`FAILED: ${r.error}`);
    }
  };
  const { verifySettingsSpacing } = await import("./demo_p_spacing_1.mjs");
  const { verifyAskLucidEdge } = await import("./demo_p_asklucid_edge_1.mjs");
  const closeAld = async () => { const x = await center(".ald .ald-close"); if (x?.hit) { await page.mouse.click(x.x, x.y); await pause(400); } };
  await runExtra("P-SPACING.1 (Ask Lucid closed)", async () => { await closeAld(); return verifySettingsSpacing(page); });
  await runExtra("P-SPACING.1 (Ask Lucid docked right)", async () => {
    const shown = await page.evaluate(() => [...document.querySelectorAll(".ald")].some((d) => d.getBoundingClientRect().width > 0));
    if (!shown) {
      const tb = await center("#tbAskLucid");
      assert(tb?.hit, "#tbAskLucid is covered");
      await page.mouse.click(tb.x, tb.y);
      await pause(700);
    }
    const b = await until(() => center('.ald .ald-tool[aria-label="Dock right"]'), "no Dock right button");
    await page.mouse.click(b.x, b.y);
    await pause(500);
    return verifySettingsSpacing(page);
  });
  await runExtra("P-ASKLUCID.EDGE1", () => verifyAskLucidEdge(page));
  return results;
}

/** The served bundle carries the new code (renderer edits are invisible until build-renderer). */
export async function servedBytes(url) {
  const js = await (await fetch(new URL("app.js", url))).text();
  return { appJsBytes: js.length, hasModelEndpointsRoute: js.includes("/api/model-endpoints"), hasLpRowWrap: js.includes("lp-row-wrap"), hasLpCtx: js.includes("lpCtx") };
}

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else { try { process.kill(-child.pid, "SIGTERM"); } catch { child.kill("SIGTERM"); } }
}

function findBrowser() {
  const c = [process.env.LUCID_DEMO_BROWSER,
    "C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
    "/usr/bin/google-chrome", "/usr/bin/chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].filter(Boolean);
  const hit = c.find((p) => existsSync(p));
  if (!hit) throw new Error("No Chrome or Edge found; set LUCID_DEMO_BROWSER.");
  return hit;
}

async function bootEngine(repo, port) {
  const bun = process.versions.bun ? process.execPath : "bun";
  const child = spawn(bun, [join(repo, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port)], { cwd: repo, stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32" });
  let log = "";
  child.stdout.on("data", (d) => { log += d; });
  child.stderr.on("data", (d) => { log += d; });
  for (const end = Date.now() + 150_000; !/QA fleet engine ready/.test(log); await pause(300)) {
    if (child.exitCode !== null) throw new Error(`QA engine exited (${child.exitCode}):\n${log}`);
    if (Date.now() > end) { killTree(child); throw new Error(`QA engine not ready in time:\n${log}`); }
  }
  // The QA root as the launcher recorded it in fleet.json (not rebuilt from tmpdir(): CodeQL js/insecure-temporary-file).
  const { root } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${port}`, "fleet.json"), "utf8"));
  return { child, home: join(root, "home"), url: `http://127.0.0.1:${port}/` };
}

async function bootBrowser(cdpPort, url) {
  const profile = mkdtempSync(join(tmpdir(), "lucid-demo-local8-profile-"));
  const child = spawn(findBrowser(), [`--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--window-size=1500,1000",
    // An occluded or unfocused window must keep rendering and taking input on a busy desktop.
    "--disable-features=CalculateNativeWinOcclusion", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling", url], { stdio: "ignore", detached: process.platform !== "win32" });
  const browserURL = `http://127.0.0.1:${cdpPort}`;
  for (const end = Date.now() + 30_000; ; await pause(300)) {
    try { if ((await fetch(`${browserURL}/json/version`)).ok) break; } catch { /* not up yet */ }
    if (Date.now() > end) throw new Error(`browser did not open CDP on ${cdpPort}`);
  }
  return { child, profile, browserURL };
}

if (process.argv[1]?.endsWith("demo_p_local_8.mjs")) {
  const repo = resolve(process.env.LUCID_DEMO_REPO ?? join(HERE, "..", ".."));
  const out = resolve(process.env.LUCID_DEMO_OUT ?? join(HERE, "..", "..", "..", "qa-out", "Local8Ship"));
  const port = Number(process.env.LUCID_DEMO_PORT ?? 7831);
  const cdpPort = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9341);
  mkdirSync(out, { recursive: true });
  const report = { demo: "P-LOCAL.8", repo, startedAt: new Date().toISOString(), ok: false };
  let engine = null, chrome = null, browser = null, fake = null;
  try {
    fake = await startFakeModels();
    report.fakeBaseUrl = fake.baseUrl;
    let url = process.env.LUCID_DEMO_URL, home = process.env.LUCID_DEMO_HOME;
    if (!url) { engine = await bootEngine(repo, port); url = engine.url; home = engine.home; }
    report.url = url;
    if (home) report.seeded = seedEndpointFiles(home, fake.baseUrl);
    report.served = await servedBytes(url);
    const { default: puppeteer } = await import("puppeteer-core");
    const endpoint = process.env.LUCID_DEMO_CDP_URL;
    let browserURL = process.env.LUCID_DEMO_BROWSER_URL;
    if (!endpoint && !browserURL) { chrome = await bootBrowser(cdpPort, url); browserURL = chrome.browserURL; }
    browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 600_000 });
    let page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) { page = await browser.newPage(); await page.goto(url, { waitUntil: "domcontentloaded", timeout: 600_000 }); }
    page.setDefaultNavigationTimeout(600_000);
    report.cases = await verifyLocal8(page, url, fake.baseUrl, out, process.env.LUCID_DEMO_EXTRA === "1");
    // A floating Ask Lucid that opened on top of a control under test (the user drags it away) is reported once.
    const floatHits = report.cases.filter((c) => c.floatMoved?.length).map((c) => ({ case: c.case, covered: c.floatMoved, attempts: c.floatAttempts ?? [] }));
    if (floatHits.length) report.findings = [{ id: "F-ASKFLOAT-SETTINGS", note: "the floating Ask Lucid opens over Settings controls; it had to be dragged aside, made shorter, or minimized (same root cause as F-ASKFLOAT-PICK on #868)", cases: floatHits }];
    const servedOk = report.served.hasModelEndpointsRoute && report.served.hasLpRowWrap;
    report.ok = servedOk && report.cases.every((c) => c.ok);
    for (const c of report.cases) console.log(`${c.ok ? "ok  " : "FAIL"} ${c.case}${c.error ? `: ${c.error}` : ""}`);
    console.log(`served /app.js: /api/model-endpoints=${report.served.hasModelEndpointsRoute} lp-row-wrap=${report.served.hasLpRowWrap} lpCtx=${report.served.hasLpCtx}`);
  } catch (e) {
    report.error = String(e?.stack ?? e);
    console.error(report.error);
  } finally {
    report.finishedAt = new Date().toISOString();
    if (browser) { if (chrome) await browser.close().catch(() => {}); else await browser.disconnect().catch(() => {}); }
    if (chrome) { killTree(chrome.child); await pause(500); try { rmSync(chrome.profile, { recursive: true, force: true }); } catch { /* the profile may still be locked */ } }
    if (engine) killTree(engine.child);
    if (fake) fake.server.close();
    writeFileSync(join(out, "result.json"), JSON.stringify(report, null, 2));
    console.log(report.ok ? `P-LOCAL.8 passed: ${report.cases.length} cases. ${join(out, "result.json")}` : `P-LOCAL.8 FAILED. ${join(out, "result.json")}`);
    process.exitCode = report.ok ? 0 : 1;
  }
}
