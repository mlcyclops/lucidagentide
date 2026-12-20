// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_search_1.mjs
//
// P-SEARCH.1 (ADR-0746): real-browser proof of global fuzzy search. Drives real keyboard and mouse input and
// asserts what the user sees, at 1440x900 and at a narrow window (900x800, then narrower until the titlebar pill
// collapses to its icon):
//   1. "/" with focus on the page opens the palette, its input has focus, no "/" lands anywhere;
//   2. typing `dark theme` then Enter opens Settings with the Theme card open;
//   3. fuzzy subsequences (`sttngs thm`, `secrty`) list the intended item in the top 3;
//   4. "/" in the composer types a "/" and leaves the palette closed;
//   5. the titlebar pill is the topmost element at its center (full and icon-only) and a click opens the palette;
//   6. Esc closes it; Ctrl+K toggles it;
//   7. a query with no match says `Nothing matches "<q>"`;
//   8. `knowledge` + Enter opens the Knowledge graph; a sidebar session title is found and Enter opens it;
//   9. auditBoxes (ADR-0633) passes on .titlebar and on .palette.show;
//  10. at narrow widths the window controls stay on screen and the model name is cut only at the last fold level.
// The caller owns the page, first-run setup, engine and browser lifecycle; run it against an isolated QA engine
// (desktop/scripts/fleet_demo/start_qa_fleet.mjs) or a second instance, never a user's working session. It needs
// at least one session in the sidebar (send one prompt first). The viewport emulation is cleared afterwards.
//
// Run: LUCID_DEMO_CDP_URL=ws://... LUCID_DEMO_URL=http://127.0.0.1:<port>/ node desktop/scripts/demo_p_search_1.mjs

import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export async function verifySearch(page) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const results = [];
  const paletteOpen = () => page.evaluate(() => !!document.querySelector(".palette.show"));
  const titles = () => page.evaluate(() => [...document.querySelectorAll(".palette.show .pal-item .t")].map((n) => n.textContent.trim()));
  // Every text field's value but the search input's own (opening clears it), to prove a "/" that should open
  // search typed into none of them.
  const fieldValues = () => page.evaluate(() => [...document.querySelectorAll("input, textarea")].filter((n) => !n.closest(".palette")).map((n) => n.value).join("\u0000"));
  const audit = async (sel, where) => {
    const v = await page.evaluate(auditBoxes, sel, MIN_GAP);
    assert(v.length === 0, `${where}: auditBoxes(${sel}) found ${v.length}: ${v.join("; ")}`);
  };
  const closePalette = async () => {
    if (await paletteOpen()) await page.keyboard.press("Escape");
    await page.waitForFunction(() => !document.querySelector(".palette.show"), { timeout: 3000 });
  };
  // Focus nothing: a fresh chat view with the composer blurred, as after a click on empty space.
  const focusPage = async () => {
    await closePalette();
    if (await page.evaluate(() => !document.querySelector("#settings")?.hidden)) {
      await page.click("#setClose");
      await page.waitForFunction(() => document.querySelector("#settings")?.hidden, { timeout: 3000 })
        .catch(() => { throw new Error("Close settings (#setClose) did not close Settings"); });
    }
    await page.evaluate(() => (document.activeElement instanceof HTMLElement ? document.activeElement.blur() : undefined));
  };
  const backToChat = () => page.click('.rail-btn[data-rail="chat"]');
  const search = async (query) => {
    await focusPage();
    await page.keyboard.press("/");
    await page.waitForSelector(".palette.show", { visible: true, timeout: 3000 })
      .catch(() => { throw new Error(`"/" did not open search before typing "${query}"`); });
    await page.keyboard.type(query, { delay: 25 });
    await pause(150);
  };
  // The pill at the current size: box, whether the topmost element at its center is the pill, and its label state.
  const pill = () => page.evaluate(() => {
    const p = document.querySelector("#tbSearch");
    if (!p) return null;
    const r = p.getBoundingClientRect();
    const label = p.querySelector(".tb-search-l");
    const shown = r.width > 0 && getComputedStyle(p).display !== "none" && getComputedStyle(p).visibility !== "hidden";
    const hit = shown ? document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) : null;
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height, shown, hits: !!hit && p.contains(hit),
      under: hit ? `${hit.tagName}.${hit.className}` : "nothing", iconOnly: !label || label.getBoundingClientRect().width === 0 };
  });
  const clickPill = async (where) => {
    const b = await pill();
    assert(b && b.shown, `${where}: the titlebar search pill #tbSearch is missing or hidden`);
    assert(b.hits, `${where}: the pill is covered at its center by ${b.under}`);
    await page.mouse.click(b.x, b.y);
    await page.waitForSelector(".palette.show", { visible: true, timeout: 3000 })
      .catch(() => { throw new Error(`${where}: clicking the pill did not open search`); });
    assert(await page.evaluate(() => document.activeElement === document.querySelector(".palette.show input")), `${where}: the search input is not focused after a pill click`);
    return b;
  };
  // Criterion 10: controls on screen; the model name ends in an ellipsis only at the last fold level.
  const fit = async (where) => {
    const f = await page.evaluate(() => {
      const bar = document.querySelector(".titlebar");
      const ctl = [...document.querySelectorAll(".win-ctrls button")].filter((b) => b.getBoundingClientRect().width > 0);
      const name = document.querySelector("#modelName");
      return { vw: innerWidth, ctlRight: Math.max(0, ...ctl.map((b) => b.getBoundingClientRect().right)), ctl: ctl.length,
        overflow: bar.scrollWidth - bar.clientWidth,
        nameCut: !!name && name.scrollWidth > name.clientWidth + 1, lastLevel: bar.classList.contains("tb-fold-name") };
    });
    assert(f.overflow <= 1, `${where}: the titlebar overflows by ${f.overflow}px`);
    assert(f.ctl === 0 || f.ctlRight <= f.vw, `${where}: window controls run off screen (${f.ctlRight} > ${f.vw})`);
    assert(!f.nameCut || f.lastLevel, `${where}: the model name is cut before the optional chips and zoom folded`);
    return f;
  };

  const startVp = await page.evaluate(() => ({ width: innerWidth, height: innerHeight }));
  try {
    for (const vp of [{ width: 1440, height: 900 }, { width: 900, height: 800 }]) {
      const where = `${vp.width}x${vp.height}`;
      await page.setViewport(vp);
      await pause(400);
      await backToChat();
      const entry = { viewport: where };

      // 1. "/" opens search with its input focused, and types nothing anywhere.
      await focusPage();
      const before = await fieldValues();
      await page.keyboard.press("/");
      await page.waitForSelector(".palette.show", { visible: true, timeout: 3000 })
        .catch(() => { throw new Error(`${where}: "/" with focus on the page did not open search (.palette.show)`); });
      assert(await page.evaluate(() => document.activeElement === document.querySelector(".palette.show input")), `${where}: the search input is not document.activeElement after "/"`);
      assert(await page.evaluate(() => document.querySelector(".palette.show input").value === ""), `${where}: the "/" that opened search was typed into the search box`);
      assert(await fieldValues() === before, `${where}: a "/" was typed into a field`);
      await page.waitForFunction(() => document.querySelectorAll(".palette.show .pal-item").length > 0, { timeout: 3000 });
      await audit(".palette.show", `${where} open search`);

      // 2. `dark theme` + Enter opens Settings at the Theme card.
      await page.keyboard.type("dark theme", { delay: 25 });
      await pause(150);
      entry.darkTheme = (await titles()).slice(0, 3);
      await page.keyboard.press("Enter");

      // D2: "/" pressed ~50 ms after Enter on a Settings result, while that result is still settling (it opens the card
      // and used to move focus there in a deferred step), keeps every typed key in search.
      await pause(50);
      await page.keyboard.press("/");
      await page.keyboard.type("sttngs thm", { delay: 25 });
      await page.waitForFunction(() => !document.querySelector("#settings")?.hidden && document.querySelector('#setBody [data-sec="theme"]')?.classList.contains("open"), { timeout: 4000 })
        .catch(() => { throw new Error(`${where}: "dark theme" + Enter did not open Settings with the Theme card open (top: ${entry.darkTheme.join(" | ")})`); });
      await pause(400);
      const raced = await page.evaluate(() => { const i = document.querySelector(".palette.show input"); return { open: !!i, focused: !!i && document.activeElement === i, value: i?.value ?? "" }; });
      assert(raced.open && raced.focused && raced.value === "sttngs thm", `${where}: "/" right after opening Settings lost the search field: ${JSON.stringify(raced)}`);
      // Esc closes only search, never Settings under it.
      await page.keyboard.press("Escape");
      await page.waitForFunction(() => !document.querySelector(".palette.show"), { timeout: 2000 })
        .catch(() => { throw new Error(`${where}: Esc did not close search over Settings`); });
      assert(await page.evaluate(() => !document.querySelector("#settings")?.hidden), `${where}: Esc in search also closed Settings`);

      // Edge: in the Settings search box "/" is a character.
      await page.click("#setSearch");
      await page.keyboard.press("/");
      await pause(200);
      const setSearch = await page.evaluate(() => ({ value: document.querySelector("#setSearch").value, open: !!document.querySelector(".palette.show") }));
      assert(setSearch.value.endsWith("/") && !setSearch.open, `${where}: "/" in the Settings search gave "${setSearch.value}", search open ${setSearch.open}`);
      await page.keyboard.press("Backspace");

      // 3. Fuzzy subsequences rank the intended item in the top 3.
      for (const [query, want] of [["sttngs thm", /^Settings: Theme$/], ["secrty", /Security/]]) {
        await search(query);
        const top = (await titles()).slice(0, 3);
        assert(top.some((t) => want.test(t)), `${where}: "${query}" top 3 lacks ${want}: ${top.join(" | ")}`);
        entry[query] = top;
      }

      // 7. No match says so.
      await search("zzqxjvq");
      const empty = await page.evaluate(() => document.querySelector(".palette.show .pal-empty")?.textContent.trim() ?? "");
      assert(/^Nothing matches ["\u201c]zzqxjvq["\u201d]$/.test(empty), `${where}: a query with no match shows "${empty}"`);

      // 6. Esc closes; with no blur in between, "/" opens it again right away (focus went back where it was), types
      // nothing anywhere, and after running an action (one that moves no focus) "/" still opens it; Ctrl+K toggles.
      await page.keyboard.press("Escape");
      await page.waitForFunction(() => !document.querySelector(".palette.show"), { timeout: 2000 })
        .catch(() => { throw new Error(`${where}: Esc did not close search`); });
      const reopen = async (step) => {
        const fields = await fieldValues();
        await page.keyboard.press("/");
        await page.waitForSelector(".palette.show", { visible: true, timeout: 2000 })
          .catch(() => { throw new Error(`${where}: "/" ${step} did not open search again`); });
        assert(await page.evaluate(() => document.activeElement === document.querySelector(".palette.show input")), `${where}: "/" ${step}: the search input is not focused`);
        assert(await fieldValues() === fields, `${where}: "/" ${step} typed into a field`);
      };
      await reopen("right after Esc");
      await page.keyboard.type("Refresh dashboards now", { delay: 15 });
      await pause(150);
      assert((await titles())[0] === "Refresh dashboards now", `${where}: "Refresh dashboards now" is not the top result: ${(await titles()).slice(0, 3).join(" | ")}`);
      await page.keyboard.press("Enter");
      await page.waitForFunction(() => !document.querySelector(".palette.show"), { timeout: 2000 });
      await pause(200);
      await reopen("after running an action");
      await page.keyboard.press("Escape");
      await page.waitForFunction(() => !document.querySelector(".palette.show"), { timeout: 2000 });
      for (const want of [true, false]) {
        await page.keyboard.down("Control"); await page.keyboard.press("k"); await page.keyboard.up("Control");
        await pause(150);
        assert(await paletteOpen() === want, `${where}: Ctrl+K did not ${want ? "open" : "close"} search`);
      }

      // 4. In the composer "/" is a character.
      await page.click("#input");
      await page.keyboard.press("/");
      await pause(250);
      const composer = await page.evaluate(() => ({ value: document.querySelector("#input").value, open: !!document.querySelector(".palette.show") }));
      assert(composer.value.endsWith("/") && !composer.open, `${where}: "/" in the composer gave value "${composer.value}", search open ${composer.open}`);
      await page.keyboard.press("Backspace");
      await page.keyboard.press("Escape");

      // 8. Views by name, then a session by its title.
      await search("knowledge");
      entry.knowledge = (await titles()).slice(0, 3);
      await page.keyboard.press("Enter");
      await page.waitForFunction(() => document.querySelector(".rail-btn.active")?.dataset.rail === "knowledge" && document.querySelector("#kgCanvas")?.getBoundingClientRect().width > 0, { timeout: 4000 })
        .catch(() => { throw new Error(`${where}: "knowledge" + Enter did not open the Knowledge graph (top: ${entry.knowledge.join(" | ")})`); });
      await backToChat();
      const sess = await page.evaluate(() => { const s = document.querySelector("#sessList .sess[data-sid]:not([data-imported])"); return s ? { sid: s.dataset.sid, title: s.querySelector(".t").textContent.trim() } : null; });
      assert(sess, `${where}: no session in the sidebar to search for (send one prompt first)`);
      await focusPage();
      // Leave it first (through search too: the sidebar may be collapsed), so opening it again is visible: the
      // thread empties. A confirm toast appears only while a turn runs.
      const threadHas = (text) => page.evaluate((t) => [...document.querySelectorAll("#thread .msg")].some((m) => m.textContent.includes(t)), text);
      if (await threadHas(sess.title)) {
        await search("new session");
        await page.keyboard.press("Enter");
        const confirm = await page.waitForFunction(() => [...document.querySelectorAll(".toast button, .sheet button")].find((b) => b.textContent.trim() === "New session" && b.getBoundingClientRect().width > 0), { timeout: 1500 }).catch(() => null);
        const box = await confirm?.asElement()?.boundingBox();
        if (box) await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
        await page.waitForFunction((t) => ![...document.querySelectorAll("#thread .msg")].some((m) => m.textContent.includes(t)), { timeout: 4000 }, sess.title)
          .catch(() => { throw new Error(`${where}: "new session" from search did not leave session ${sess.sid}`); });
      }
      await search(sess.title);
      entry.session = (await titles()).slice(0, 3);
      assert(entry.session[0] === sess.title, `${where}: session "${sess.title}" is not the top result: ${entry.session.join(" | ")}`);
      await page.keyboard.press("Enter");
      await page.waitForFunction((sid, t) => !!document.querySelector(`#sessList .sess.active[data-sid="${sid}"]`) && [...document.querySelectorAll("#thread .msg")].some((m) => m.textContent.includes(t)), { timeout: 6000 }, sess.sid, sess.title)
        .catch(() => { throw new Error(`${where}: Enter on session "${sess.title}" did not open it`); });

      // Fleet agents join the list a round trip after search opens ("Agent: <name>"); Enter attaches the composer
      // to that lane. With no attachable lane the list simply has none and search works as above.
      await search("agent:");
      await pause(1500);
      const agents = (await titles()).filter((t) => t.startsWith("Agent: "));
      entry.agents = agents.length;
      if (agents.length) {
        const name = agents[0].slice("Agent: ".length);
        await page.click(".palette.show input", { count: 3 }); // select the query, then type the exact title
        await page.keyboard.type(agents[0], { delay: 10 });
        await pause(300);
        assert((await titles())[0] === agents[0], `${where}: "${agents[0]}" is not the top result for its own title`);
        await page.keyboard.press("Enter");
        await page.waitForFunction((n) => document.querySelector(".composer-wrap")?.classList.contains("on-lane") && (document.querySelector(".composer-target-label")?.textContent ?? "").includes(n), { timeout: 6000 }, name)
          .catch(() => { throw new Error(`${where}: Enter on "${agents[0]}" did not attach the composer to that lane`); });
        await page.click(".composer-target-back");
        await page.waitForFunction(() => !document.querySelector(".composer-wrap")?.classList.contains("on-lane"), { timeout: 4000 })
          .catch(() => { throw new Error(`${where}: leaving lane "${name}" did not return the composer to the main chat`); });
      } else {
        await closePalette();
      }

      // 5 and 9. The pill is on top and opens search; the titlebar and open search pass the spacing audit.
      await focusPage();
      entry.pill = await clickPill(where);
      await audit(".palette.show", `${where} search from pill`);
      await closePalette();
      await audit(".titlebar", where);
      entry.fit = await fit(where);
      results.push(entry);
    }

    // 5 and 10 at the collapse point: narrow until the pill is an icon; it still hits and opens search.
    let icon = null;
    for (let width = 900; width >= 560 && !icon; width -= 20) {
      await page.setViewport({ width, height: 800 });
      await pause(250);
      const where = `${width}x800`;
      await fit(where);
      const b = await pill();
      if (b?.shown && b.iconOnly) {
        assert(b.w <= 32 && Math.abs(b.w - b.h) <= 2, `${where}: icon-only pill is ${b.w}x${b.h}, not a ~28px circle`);
        await clickPill(`${where} icon-only`);
        await closePalette();
        await audit(".titlebar", `${where} icon-only`);
        icon = { viewport: where, w: b.w, h: b.h };
      }
    }
    assert(icon, "the pill never collapsed to its icon between 900 and 560 px wide");
    results.push({ iconOnly: icon });
  } finally {
    await closePalette().catch(() => {});
    await page.setViewport(null).catch(() => page.setViewport(startVp).catch(() => {}));
  }
  return results;
}

// Review round (PR #763): overlays, imported-session consent, titlebar drag margin. Real input only. Every cell
// (step x theme x viewport) is recorded pass/fail with its reason; nothing throws, so one defect does not hide the rest.
// Needs the isolated QA engine's fleet.json (LUCID_DEMO_QA_ROOT or <tmp>/lucid-qa-fleet-<port>) to seed an imported session.
export const THEMES = ["lucid-dark", "lucid-light", "contrast"];
export const VIEWPORTS = [{ width: 1440, height: 900 }, { width: 960, height: 640 }, { width: 940, height: 600 }];

export async function verifySearchOverlays(page, base) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const cells = [];
  const until = async (read, what, ms = 8000) => {
    for (const end = Date.now() + ms; ; await pause(150)) { const v = await read(); if (v) return v; assert(Date.now() < end, what); }
  };
  const paletteOpen = () => page.evaluate(() => !!document.querySelector(".palette.show"));
  const blur = () => page.evaluate(() => { if (document.activeElement instanceof HTMLElement) document.activeElement.blur(); });
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const center = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s); if (!n) return null;
    const r = n.getBoundingClientRect(); if (r.width === 0) return null;
    const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: !!at && (at === n || n.contains(at)), under: at ? `${at.tagName}.${at.className}` : "nothing" };
  }, sel);
  const clickReal = async (sel, what) => {
    let c = await until(() => center(sel), `${what}: not on screen (${sel})`);
    if (!c.top) { await dismissToasts(); await pause(400); c = await center(sel); }
    assert(c?.top, `${what}: covered at its center by ${c?.under}`);
    await page.mouse.click(c.x, c.y); await pause(250);
  };
  const closePalette = async () => { if (await paletteOpen()) await page.keyboard.press("Escape"); await page.waitForFunction(() => !document.querySelector(".palette.show"), { timeout: 3000 }); };
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const port = new URL(base).port;
  const fleet = JSON.parse(readFileSync(join(process.env.LUCID_DEMO_QA_ROOT ?? join(tmpdir(), `lucid-qa-fleet-${port}`), "fleet.json"), "utf8"));
  const sessRoot = join(fleet.root, "home", ".omp", "agent", "sessions");
  const ws = await page.evaluate(async (t) => { const j = await (await fetch("/api/workspace", { headers: { "x-lucid-token": t } })).json(); return (j?.data ?? j)?.current; }, token);
  const stamp = Date.now().toString(36);
  const sid = `srchdemo-${stamp}`;
  const title = `Srch consent demo ${stamp}`;
  const seedDir = join(sessRoot, "srchdemo-seed");
  mkdirSync(seedDir, { recursive: true });
  const seedFile = join(seedDir, `${sid}.jsonl`);
  const ln = (o) => JSON.stringify(o);
  writeFileSync(seedFile, [
    ln({ type: "session", version: 3, id: sid, timestamp: new Date().toISOString(), cwd: ws }),
    ln({ type: "message", message: { role: "user", content: [{ type: "text", text: title }], timestamp: Date.now() } }),
    ln({ type: "message", message: { role: "assistant", provider: "anthropic", model: "claude-demo", usage: { input: 1, output: 1 }, content: [{ type: "text", text: "Imported reply." }], timestamp: Date.now() } }),
  ].join("\n"));
  const dl = mkdtempSync(join(tmpdir(), "lucid-srchdemo-dl-"));
  const cdp = await page.target().createCDPSession();
  let exported = null; // path of the history file, made once through the real Export dialog
  let wiped = false;
  const sessRow = () => page.evaluate((id) => !!document.querySelector(`#sessList .sess[data-sid="${id}"]`), sid);
  const repaint = async () => { await page.goto(base, { waitUntil: "domcontentloaded" }); await page.waitForSelector("#sessList", { timeout: 30000 }); await pause(500); };
  const gates = async () => { // first-run gates of a fresh profile appear a beat after load; clear until none shows for 2 s
    for (let quiet = 0; quiet < 8; await pause(250)) {
      const skip = await page.$("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]");
      if (!skip) { quiet++; continue; }
      quiet = 0; await skip.click().catch(() => {});
    }
  };
  const reset = async () => { // leave nothing from the last cell: palette, Orbit, IDE, toasts
    await closePalette().catch(() => {});
    await page.evaluate(() => { document.querySelector("#orbitView [data-orbit-close]")?.click(); document.querySelector("#idePanel.open #ideClose")?.click(); document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()); });
    await pause(500); await gates();
    await page.click('.rail-btn[data-rail="chat"]').catch(() => {});
  };

  const ensureSidebar = async () => { // the Sessions list is collapsed at narrow widths and after some overlays
    if (await page.evaluate(() => document.querySelector("#sidebar")?.getBoundingClientRect().width > 50)) return;
    await clickReal("#sideToggle", "Sessions panel toggle");
    await until(() => page.evaluate(() => document.querySelector("#sidebar")?.getBoundingClientRect().width > 50), "the Sessions panel did not open");
  };
  /** Seed -> Export dialog -> wipe -> Import via the file chooser; leaves the result dialog OPEN (step 1 uses it). */
  const importOpen = async () => {
    await dismissToasts(); await ensureSidebar();
    if (!exported) {
      await until(() => sessRow(), "the seeded session never appeared in the Sessions list", 20000);
      await cdp.send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: dl }).catch(() => cdp.send("Page.setDownloadBehavior", { behavior: "allow", downloadPath: dl }));
      await clickReal("#sessHistory", "History button");
      await until(() => page.$(".popover.sx-pop.show"), "the History menu did not open");
      await clickReal('.popover.sx-pop [data-sx="export"]', "Export history...");
      await until(() => page.$("#sxExport .modal"), "the export dialog did not open");
      await clickReal("#sxExport [data-sx-act='export']", "Export");
      const name = await until(() => readdirSync(dl).find((n) => n.endsWith(".lucidhistory.json")), "no .lucidhistory.json was downloaded", 30000);
      exported = join(dl, name);
      await until(() => { try { return readFileSync(exported, "utf8").endsWith("\n"); } catch { return false; } }, "the download never completed", 10000);
    }
    if (!wiped) { rmSync(seedFile, { force: true }); wiped = true; await repaint(); await gates(); }
    await ensureSidebar();
    await clickReal("#sessHistory", "History button");
    await until(() => page.$(".popover.sx-pop.show"), "the History menu did not open");
    const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 10000 }), clickReal('.popover.sx-pop [data-sx="import"]', "Import history...")]);
    await chooser.accept([exported]);
    await until(() => page.$("#sxImport .modal"), "the import result dialog did not open", 30000);
  };
  const okDialog = async () => { await clickReal("#sxImport [data-sx-act='ok']", "import OK"); await until(async () => !(await page.$("#sxImport")), "the import dialog stayed open"); };
  const openSearch = async () => { await page.keyboard.press("/"); await page.waitForSelector(".palette.show", { visible: true, timeout: 3000 }); };
  const toastBtn = (label) => page.evaluateHandle((l) => [...document.querySelectorAll(".toast button")].find((b) => b.textContent.trim() === l && b.getBoundingClientRect().width > 0) ?? null, label);

  const steps = {
    // 1. a real .modal-ov dialog: "/" opens nothing, focus stays in it.
    async modal() {
      await importOpen();
      try {
        const inDialog = () => page.evaluate(() => !!document.activeElement?.closest?.("#sxImport"));
        await page.focus("#sxImport [data-sx-act='ok']");
        assert(await page.evaluate(() => !!document.querySelector(".modal-ov")), "the import dialog is not a .modal-ov");
        await page.keyboard.press("/"); await pause(250);
        assert(!(await paletteOpen()), '"/" opened search over a modal dialog');
        assert(await inDialog(), "focus left the dialog after \"/\"");
      } finally { await okDialog().catch(() => {}); }
    },
    // 2. Fleet Orbit: "/" opens search over it; Esc closes only search.
    async orbit() {
      await page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "orbit"));
      await closePalette().catch(() => {});
      const orbitUp = () => page.evaluate(() => { const o = document.getElementById("orbitView"); return !!o && !o.hidden && o.classList.contains("open"); });
      let note = "";
      try {
        await clickReal("#ctFleet", "Fleet button");
        await until(orbitUp, "the Fleet Orbit did not open");
        const x = await page.evaluate(() => { const r = document.querySelector("#orbitView [data-orbit-close]")?.getBoundingClientRect(); return r ? { right: Math.round(r.right), vw: innerWidth } : null; });
        if (x && x.right > x.vw) note = `PRODUCT DEFECT (not search): Orbit close button right edge ${x.right}px is past the ${x.vw}px viewport; `;
        await blur();
        await openSearch();
        assert(await page.evaluate(() => document.activeElement === document.querySelector(".palette.show input")), "search input not focused over the Orbit");
        await page.keyboard.press("Escape"); await pause(300);
        assert(!(await paletteOpen()), "Esc did not close search");
        assert(await orbitUp(), "Esc closed the Fleet Orbit along with search");
        return `${note}Esc closed only search`;
      } finally {
        if (await orbitUp()) { await page.evaluate(() => document.querySelector("#orbitView [data-orbit-close]")?.click()); await pause(450); }
        await page.evaluate(() => localStorage.removeItem("lucid.fleetHome.v1"));
      }
    },
    // 3. imported session: consent toast, Cancel opens nothing, Open opens it.
    async consent() {
      await importOpen(); await okDialog();
      await until(() => sessRow(), "the imported session is not listed");
      assert(await page.evaluate((id) => document.querySelector(`#sessList .sess[data-sid="${id}"]`)?.hasAttribute("data-imported"), sid), "the session is not labeled imported");
      const opened = () => page.evaluate((id, t) => !!document.querySelector(`#sessList .sess.active[data-sid="${id}"]`) && [...document.querySelectorAll("#thread .msg")].some((m) => m.textContent.includes(t)), sid, title);
      await dismissToasts(); await blur();
      if (await opened()) { // an earlier cell left it open: leave it through search, so Cancel can be seen to open nothing
        await openSearch(); await page.keyboard.type("new session", { delay: 15 }); await pause(200); await page.keyboard.press("Enter");
        const c = await page.waitForFunction(() => [...document.querySelectorAll(".toast button, .sheet button")].find((b) => b.textContent.trim() === "New session" && b.getBoundingClientRect().width > 0), { timeout: 1500 }).catch(() => null);
        const cb = await c?.asElement()?.boundingBox();
        if (cb) await page.mouse.click(cb.x + cb.width / 2, cb.y + cb.height / 2);
        await until(async () => !(await opened()), "could not leave the imported session before the consent check", 5000);
        await dismissToasts(); await blur();
      }
      for (const choice of ["Cancel", "Open"]) {
        await closePalette().catch(() => {}); await blur();
        await openSearch();
        await page.keyboard.type(title, { delay: 15 }); await pause(200);
        const top = await page.evaluate(() => document.querySelector(".palette.show .pal-item .t")?.textContent.trim());
        assert(top === title, `the imported session is not the top result (got "${top}")`);
        await page.keyboard.press("Enter");
        const h = await until(async () => { const x = await toastBtn(choice); return x.asElement() ? x : null; }, `no "${choice}" in the consent toast`, 3000);
        assert(await page.evaluate(() => [...document.querySelectorAll(".toast")].some((t) => t.textContent.includes("Open an imported session?"))), "toast title is not \"Open an imported session?\"");
        assert(!(await opened()), "the imported session opened before consent");
        const b = await h.asElement().boundingBox();
        await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2); await pause(500);
        if (choice === "Cancel") assert(!(await opened()), "Cancel still opened the session");
        else await until(opened, "Open did not open the imported session", 5000);
      }
    },
    // 4. IDE panel Monaco editor focused: "/" is typed into it.
    async ide() {
      let btn = await page.$("#thread .code-ide-btn");
      if (!btn) { // no code block in this QA thread: a fixture block drives the app's own delegated click handler
        await page.evaluate(() => { const t = document.querySelector("#thread"); const pre = document.createElement("pre"); pre.id = "srchFixturePre"; pre.innerHTML = '<code>const a = 1;\nconst b = 2;\n</code><button class="code-ide-btn" type="button" data-lang="ts">View in IDE</button>'; t.appendChild(pre); });
        btn = await page.$("#srchFixturePre .code-ide-btn");
      }
      try {
        await btn.evaluate((n) => n.scrollIntoView({ block: "center" })); await pause(150);
        const b = await btn.boundingBox(); await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
        await until(() => page.evaluate(() => document.querySelector("#idePanel.open .monaco-editor")), "the IDE Monaco editor did not load", 20000);
        await clickReal("#ideEdit", "IDE Edit");
        const ed = await page.$("#idePanel .monaco-editor .view-lines");
        const eb = await ed.boundingBox(); await page.mouse.click(eb.x + 40, eb.y + 10); await pause(200);
        assert(await page.evaluate(() => !!document.activeElement?.closest?.(".monaco-editor")), "the Monaco editor did not take focus");
        await page.keyboard.press("/"); await pause(250);
        assert(!(await paletteOpen()), '"/" opened search from the focused Monaco editor');
        const got = await page.evaluate(() => document.querySelector("#idePanel .view-lines")?.textContent.includes("/"));
        assert(got, 'the "/" was not typed into the editor');
        await page.keyboard.press("Backspace");
      } finally {
        await page.click("#ideClose").catch(() => {}); await pause(300);
        await page.evaluate(() => document.querySelector("#srchFixturePre")?.remove());
      }
    },
    // 5. Ask Lucid in each dock mode.
    async askLucid() {
      const panelOpen = () => page.evaluate(() => { const d = document.querySelector(".ald"); return !!d && !d.hidden && getComputedStyle(d).display !== "none" && d.getBoundingClientRect().width > 0; });
      if (!(await panelOpen())) await clickReal("#tbAskLucid", "Ask Lucid button");
      await until(panelOpen, "Ask Lucid did not open");
      const startMode = await page.evaluate(() => document.querySelector('.ald [aria-pressed="true"].ald-tool')?.getAttribute("aria-label") ?? null);
      const notes = []; const bad = [];
      try {
        for (const mode of ["Dock right", "Dock bottom", "Float"]) {
          await page.click(`.ald .ald-tool[aria-label="${mode}"]`); await pause(500);
          await closePalette().catch(() => {});
          const f = await page.$('.ald .al-input');
          assert(f, `${mode}: no Ask Lucid input`);
          const fb = await f.boundingBox(); await page.mouse.click(fb.x + fb.width / 2, fb.y + fb.height / 2); await pause(150);
          await page.keyboard.press("/"); await pause(250);
          assert(!(await paletteOpen()), `${mode}: "/" with focus in Ask Lucid opened search`);
          assert(await page.evaluate(() => document.querySelector('.ald .al-input').value.endsWith("/")), `${mode}: "/" was not typed into Ask Lucid`);
          await page.keyboard.press("Backspace");
          await blur();
          await openSearch();
          const hit = await page.evaluate(() => { const i = document.querySelector(".palette.show input"); const r = i.getBoundingClientRect(); const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
            const d = document.querySelector(".ald")?.getBoundingClientRect(); return { ok: at === i, under: at ? `${at.tagName}.${at.className}` : "nothing", input: [r.left, r.top, r.right, r.bottom].map(Math.round), ald: d ? [d.left, d.top, d.right, d.bottom].map(Math.round) : null }; });
          notes.push(`${mode}: ${hit.ok ? "input topmost" : `COVERED by ${hit.under}; input ${hit.input}, ald ${hit.ald}`}`);
          if (!hit.ok) bad.push(`${mode}: the search input is covered by ${hit.under} (input ${hit.input}, Ask Lucid ${hit.ald})`);
          await closePalette();
        }
      } finally {
        await closePalette().catch(() => {});
        if (startMode) await page.click(`.ald .ald-tool[aria-label="${startMode}"]`).catch(() => {});
        await page.click("#tbAskLucid").catch(() => {}); await pause(250);
      }
      assert(bad.length === 0, bad.join(" | "));
      return notes.join("; ");
    },
    // 6. titlebar drag margin at 900 wide.
    async drag() {
      const v = await page.viewport();
      await page.setViewport({ width: 900, height: v?.height ?? 800 }); await pause(400);
      try {
        const r = await page.evaluate(() => {
          const p = document.querySelector("#tbSearch"); const b = p.getBoundingClientRect(); const y = b.top + b.height / 2;
          const region = (x) => { let n = document.elementFromPoint(x, y); const chain = []; for (; n; n = n.parentElement) { const v = getComputedStyle(n).getPropertyValue("-webkit-app-region"); chain.push(v); if (v === "drag" || v === "no-drag") return { v, el: n.tagName + "." + n.className }; } return { v: "none", el: "" }; };
          return { left: region(b.left - 40), right: region(b.right + 40), w: b.width, spacer: p.parentElement?.getBoundingClientRect().width };
        });
        assert(r.left.v === "drag" && r.right.v === "drag", `drag margin: left ${JSON.stringify(r.left)}, right ${JSON.stringify(r.right)} (pill ${Math.round(r.w)}px of spacer ${Math.round(r.spacer)}px)`);
        return `pill ${Math.round(r.w)}px of spacer ${Math.round(r.spacer)}px`;
      } finally { await page.setViewport(v ?? null); await pause(300); }
    },
  };

  const startVp = await page.evaluate(() => ({ width: innerWidth, height: innerHeight }));
  const startTheme = await page.evaluate(() => localStorage.getItem("lucid.theme"));
  // The theme is persisted server-side and wins over the localStorage mirror on boot, so set both, as Settings does.
  const putTheme = (t) => page.evaluate(async (t) => {
    if (t) localStorage.setItem("lucid.theme", t); else localStorage.removeItem("lucid.theme");
    const token = document.querySelector('meta[name="lucid-token"]')?.content ?? "";
    await fetch("/api/settings", { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, body: JSON.stringify({ theme: t ?? "" }) });
  }, t);
  try {
    const only = (process.env.LUCID_DEMO_STEPS ?? "").split(",").filter(Boolean); // optional: run a subset of steps
    for (const theme of process.env.LUCID_DEMO_STEPS ? THEMES.slice(0, 1) : THEMES) {
      await putTheme(theme);
      await repaint(); await gates();
      const applied = await page.evaluate(() => document.documentElement.dataset.theme);
      assert(applied === theme, `theme ${theme} did not apply (page shows ${applied})`);
      for (const vp of (only.length ? VIEWPORTS.slice(0, 1) : VIEWPORTS)) {
        await page.setViewport(vp); await pause(500);
        for (const [name, fn] of Object.entries(steps)) {
          if (only.length && !only.includes(name)) continue;
          if (name === "drag" && vp.width !== VIEWPORTS[1].width) continue; // sets its own 900px width: once per theme
          const cell = { step: name, theme, applied, viewport: `${vp.width}x${vp.height}` };
          try { await reset(); cell.note = (await fn()) ?? ""; cell.pass = true; }
          catch (e) { cell.pass = false; cell.error = String(e.message ?? e).slice(0, 400); await reset().catch(() => {}); }
          cells.push(cell);
        }
      }
    }
  } finally {
    await putTheme(startTheme);
    await page.setViewport(startVp).catch(() => {});
    rmSync(seedDir, { recursive: true, force: true }); rmSync(dl, { recursive: true, force: true });
    await cdp.detach().catch(() => {});
  }
  return cells;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_search_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const url = process.env.LUCID_DEMO_URL;
  if (!endpoint || !url) throw new Error("Set LUCID_DEMO_CDP_URL and LUCID_DEMO_URL to an already-running isolated QA browser and engine.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null });
  try {
    const page = (await browser.pages()).find((p) => p.url() === url);
    if (!page) throw new Error(`No existing QA page at ${url}`);
    console.log(JSON.stringify(await verifySearch(page), null, 2));
    const cells = await verifySearchOverlays(page, url);
    console.log(JSON.stringify(cells, null, 2));
    const bad = cells.filter((c) => !c.pass);
    if (bad.length) throw new Error(`${bad.length} of ${cells.length} overlay cells failed: ${bad.map((c) => `${c.step}/${c.theme}/${c.viewport}: ${c.error}`).join(" | ")}`);
    console.log("P-SEARCH.1 passed: \"/\" and the titlebar pill open search, Enter goes to the best fuzzy match (settings card, view, session), \"/\" still types in the composer, and the pill stays clickable down to its icon.");
  } finally { await browser.disconnect(); }
}
