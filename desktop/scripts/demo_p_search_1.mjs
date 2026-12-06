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
      const sess = await page.evaluate(() => { const s = document.querySelector("#sessList .sess[data-sid]"); return s ? { sid: s.dataset.sid, title: s.querySelector(".t").textContent.trim() } : null; });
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
    console.log("P-SEARCH.1 passed: \"/\" and the titlebar pill open search, Enter goes to the best fuzzy match (settings card, view, session), \"/\" still types in the composer, and the pill stays clickable down to its icon.");
  } finally { await browser.disconnect(); }
}
